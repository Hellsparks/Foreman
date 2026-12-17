//! Router-level auth tests: 401s, setup, login rate limit, API keys, logout.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use foreman_core::{auth as core_auth, db::ForemanDb, events::ServerEvent, secrets::SecretBox};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tower::ServiceExt as _;

use crate::{
    auth::{AuthState, ServerInfo, SetupCode},
    build_router,
    driver_manager::DriverManager,
    ssh_pool::SshPool,
    state::AppState,
};

const CODE: &str = "ABCD-EFGH";
pub(crate) const PW: &str = "a long password";

pub(crate) async fn app(dir: &tempfile::TempDir, with_admin: bool) -> (Router, AppState) {
    let db = ForemanDb::connect(&dir.path().join("foreman.db"))
        .await
        .expect("db");
    if with_admin {
        core_auth::create_admin(&db.pool, "admin", PW)
            .await
            .expect("admin");
    }
    let (tx, _) = broadcast::channel::<ServerEvent>(16);
    let secrets = SecretBox::from_key([3u8; 32]);
    let (key, public) = foreman_core::ssh_client::ensure_identity(&db.pool, &secrets)
        .await
        .expect("identity");
    let auth = AuthState::default();
    if let Ok(mut slot) = auth.setup_code.lock() {
        *slot = Some(SetupCode::new(CODE.into(), std::time::Instant::now()));
    }
    let library = Arc::new(
        foreman_core::library::LibraryStore::new(dir.path(), db.pool.clone()).expect("library"),
    );
    let tx = Arc::new(tx);
    let driver_manager = DriverManager::new(Arc::clone(&tx), db.pool.clone());
    let transfers = crate::transfers::Transfers::new(
        Arc::clone(&library),
        driver_manager.clone(),
        Arc::clone(&tx),
    );
    let tracking = Arc::new(crate::tracking::Tracking::new(
        Default::default(),
        Arc::new(std::sync::OnceLock::new()),
    ));
    let scheduler = crate::scheduler::Scheduler::new(
        db.pool.clone(),
        Arc::clone(&tx),
        Arc::new(crate::scheduler::LiveEnv {
            pool: db.pool.clone(),
            drivers: driver_manager.clone(),
            library: Arc::clone(&library),
            tracking: Arc::clone(&tracking),
            sent_slots: Default::default(),
            untracked: Default::default(),
        }),
    );
    let push = Arc::new(crate::push::Push::new(
        db.pool.clone(),
        Arc::new(SecretBox::from_key([2; 32])),
        None,
    ));
    let slicing = Arc::new(crate::slicing::Slicing::new(dir.path(), Arc::clone(&tx)));
    let state = AppState {
        slicing,
        tracking,
        scheduler,
        driver_manager,
        bus_tx: tx,
        foreman_db: db,
        http_client: reqwest::Client::new(),
        ssh_identity: Arc::new((key, public)),
        secrets: Arc::new(secrets),
        ssh_pool: Arc::new(SshPool::default()),
        auth: Arc::new(auth),
        info: Arc::new(ServerInfo {
            server_id: "test-id".into(),
            version: "0.0.0",
            desktop_mode: false,
            configured_host: "0.0.0.0".into(),
            port: 9090,
            hostname: "test".into(),
            magic_dns: None,
            bind: tokio::sync::watch::channel("127.0.0.1".to_owned()).0,
        }),
        library,
        transfers,
        data_dir: dir.path().to_path_buf(),
        drivers_enabled: false,
        bambu: Arc::new(crate::api::bambu_accounts::BambuSignins::new().expect("bambu")),
        native_ui: Arc::default(),
        ofd: Arc::new(crate::ofd::Ofd::new(dir.path(), String::new())),
        push,
        // Real site adapters, never called by these tests (models_web_tests swaps in fakes).
        models_web: Arc::new(crate::models_web::ModelsWeb::new(dir.path()).expect("models web")),
    };
    (
        build_router(state.clone(), std::path::PathBuf::from("frontend/dist")),
        state,
    )
}

pub(crate) async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = match body {
        Some(b) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .expect("request");
    let res = app.clone().oneshot(req).await.expect("response");
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .expect("body");
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, json)
}

fn cookie_of(headers: &axum::http::HeaderMap) -> String {
    let set = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie");
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict"));
    set.split(';').next().expect("pair").to_owned()
}

#[tokio::test]
async fn protected_routes_need_credentials() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    for uri in [
        "/api/printers",
        "/api/attention",
        "/api/auth/me",
        "/api/printers/1/files?path=/",
        "/ws/events",
        "/ws/printers/1/terminal",
    ] {
        let (s, _, b) = call(&app, "GET", uri, &[], None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(b["code"], "unauthorized");
    }
    let (s, _, _) = call(&app, "GET", "/api/health", &[], None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, b) = call(&app, "GET", "/api/info", &[], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["needs_setup"], false);
    assert_eq!(b["server_id"], "test-id");
    let (s, _, _) = call(
        &app,
        "GET",
        "/api/printers",
        &[("authorization", "Bearer fms_forged")],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn setup_code_creates_admin_once() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, false).await;

    let (_, _, b) = call(&app, "GET", "/api/info", &[], None).await;
    assert_eq!(b["needs_setup"], true);
    let (s, _, b) = call(&app, "GET", "/api/printers", &[], None).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("setup_required"))
    );

    let setup = |code: &str, pw: &str| json!({ "code": code, "username": "admin", "password": pw });
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        &[],
        Some(setup("WRNG-CODE", PW)),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        &[],
        Some(setup(CODE, "short")),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "min length 10");
    let (s, h, b) = call(&app, "POST", "/api/auth/setup", &[], Some(setup(CODE, PW))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["username"], "admin");
    let cookie = cookie_of(&h);

    // Single use: the code is spent and a second setup is refused.
    let used = state
        .auth
        .setup_code
        .lock()
        .map(|c| c.as_ref().map(|c| c.check(CODE, std::time::Instant::now())))
        .expect("lock");
    assert_eq!(used, Some(Err(crate::auth::SetupCodeError::Used)));
    let (s, _, _) = call(&app, "POST", "/api/auth/setup", &[], Some(setup(CODE, PW))).await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _, b) = call(&app, "GET", "/api/auth/me", &[("cookie", &cookie)], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["username"], "admin");
}

#[tokio::test]
async fn login_rate_limited_after_five_failures() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let body = |pw: &str| json!({ "username": "admin", "password": pw });
    for i in 1..=5 {
        let (s, _, b) = call(
            &app,
            "POST",
            "/api/auth/login",
            &[],
            Some(body("wrong one!")),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "try {i}");
        if i < 5 {
            assert!(b["error"].as_str().unwrap_or("").contains("tries left"));
        }
    }
    let (s, h, b) = call(&app, "POST", "/api/auth/login", &[], Some(body(PW))).await;
    assert_eq!(
        s,
        StatusCode::TOO_MANY_REQUESTS,
        "even the right password waits"
    );
    assert_eq!(b["code"], "rate_limited");
    assert!(h.get(header::RETRY_AFTER).is_some());
}

#[tokio::test]
async fn parallel_guesses_share_the_five_tries() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let mut tries = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let app = app.clone();
        tries.spawn(async move {
            let body = json!({ "username": "admin", "password": "wrong one!" });
            call(&app, "POST", "/api/auth/login", &[], Some(body))
                .await
                .0
        });
    }
    let got = tries.join_all().await;
    let count = |s| got.iter().filter(|g| **g == s).count();
    assert_eq!(count(StatusCode::UNAUTHORIZED), 5);
    assert_eq!(count(StatusCode::TOO_MANY_REQUESTS), 7);
}

#[tokio::test]
async fn phone_on_the_network_signs_in() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let login = json!({ "username": "admin", "password": PW });
    let set_cookie = |h: &axum::http::HeaderMap| {
        h.get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };

    // Plain HTTP on the LAN: no `Secure`, or the phone would drop the cookie.
    let (_, h, _) = call(&app, "POST", "/api/auth/login", &[], Some(login.clone())).await;
    assert!(!set_cookie(&h).contains("Secure"));

    // Behind a TLS proxy: `Secure` on login and on logout.
    let tls = ("x-forwarded-proto", "https");
    let (_, h, _) = call(&app, "POST", "/api/auth/login", &[tls], Some(login)).await;
    assert!(set_cookie(&h).ends_with("; Secure"));
    let cookie = cookie_of(&h);
    let (s, h, _) = call(
        &app,
        "POST",
        "/api/auth/logout",
        &[tls, ("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(set_cookie(&h).ends_with("; Secure"));

    // No address is login-free: a proxy on this machine makes every phone look like loopback.
    for peer in ["127.0.0.1:5000", "192.168.1.20:5000"] {
        let peer: std::net::SocketAddr = peer.parse().expect("addr");
        let req = Request::builder()
            .uri("/api/printers")
            .extension(axum::extract::ConnectInfo(peer))
            .body(Body::empty())
            .expect("request");
        let res = app.clone().oneshot(req).await.expect("response");
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{peer}");
    }
}

#[tokio::test]
async fn login_logout_and_api_keys() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;

    // Browser login → cookie only (no token in the body).
    let (s, h, b) = call(
        &app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "admin", "password": PW, "remember": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(b.get("token").is_none());
    let cookie = cookie_of(&h);
    assert!(h
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("Max-Age=2592000")));

    // Token client login → bearer.
    let (_, _, b) = call(
        &app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "admin", "password": PW, "return_token": true })),
    )
    .await;
    let bearer = format!("Bearer {}", b["token"].as_str().expect("token"));
    let (s, _, _) = call(
        &app,
        "GET",
        "/api/printers",
        &[("authorization", &bearer)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // API key: created once, works via X-Api-Key, can't manage keys, revocable.
    let (s, _, b) = call(
        &app,
        "POST",
        "/api/auth/api-keys",
        &[("cookie", &cookie)],
        Some(json!({ "name": "OrcaSlicer" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let secret = b["secret"].as_str().expect("secret").to_owned();
    let id = b["key"]["id"].as_i64().expect("id");
    let (s, _, _) = call(
        &app,
        "GET",
        "/api/printers",
        &[("x-api-key", &secret)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, list) = call(
        &app,
        "GET",
        "/api/auth/api-keys",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(!list.to_string().contains(&secret), "secret never listed");
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/api-keys",
        &[("x-api-key", &secret)],
        Some(json!({ "name": "nope" })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = call(
        &app,
        "DELETE",
        &format!("/api/auth/api-keys/{id}"),
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = call(
        &app,
        "GET",
        "/api/printers",
        &[("x-api-key", &secret)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Logout ends the cookie session; the bearer session is separate.
    let (s, h, _) = call(
        &app,
        "POST",
        "/api/auth/logout",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(h
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("Max-Age=0")));
    let (s, _, _) = call(&app, "GET", "/api/printers", &[("cookie", &cookie)], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = call(
        &app,
        "GET",
        "/api/printers",
        &[("authorization", &bearer)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

async fn bearer_login(app: &Router) -> String {
    let (_, _, b) = call(
        app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "admin", "password": PW, "return_token": true })),
    )
    .await;
    b["token"].as_str().expect("token").to_owned()
}

#[tokio::test]
async fn info_name_addresses_and_rename() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let (_, _, b) = call(&app, "GET", "/api/info", &[], None).await;
    assert_eq!(b["name"], "test", "falls back to the hostname");
    assert_eq!(
        b["addresses"],
        json!([{ "address": "127.0.0.1:9090", "kind": "loopback" }]),
        "loopback-bound server only reports loopback"
    );

    let bearer = format!("Bearer {}", bearer_login(&app).await);
    let (s, _, _) = call(
        &app,
        "PUT",
        "/api/settings/server",
        &[("authorization", &bearer)],
        Some(json!({ "name": "  " })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = call(
        &app,
        "PUT",
        "/api/settings/server",
        &[("authorization", &bearer)],
        Some(json!({ "name": "Workshop Pi" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, b) = call(&app, "GET", "/api/info", &[], None).await;
    assert_eq!(b["name"], "Workshop Pi");
    assert_eq!(b["server_id"], "test-id", "id never changes");
}

#[tokio::test]
async fn unclaimed_server_only_answers_health_info_setup() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, false).await;
    for uri in ["/api/health", "/api/info"] {
        let (s, _, _) = call(&app, "GET", uri, &[], None).await;
        assert_eq!(s, StatusCode::OK, "{uri}");
    }
    for (method, uri) in [
        ("GET", "/api/printers"),
        ("GET", "/api/auth/me"),
        ("POST", "/api/auth/login"),
        ("POST", "/api/auth/url-token"),
        ("GET", "/ws/events"),
    ] {
        let (s, _, b) = call(&app, method, uri, &[], Some(json!({}))).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(b["error"], "server not set up");
    }
}

#[tokio::test]
async fn setup_code_rate_limited_after_five_wrong_codes() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, false).await;
    let body = |code: &str| json!({ "code": code, "username": "admin", "password": PW });
    for i in 1..=5 {
        let (s, _, _) = call(
            &app,
            "POST",
            "/api/auth/setup",
            &[],
            Some(body("WRNG-CODE")),
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "try {i}");
    }
    let (s, h, _) = call(&app, "POST", "/api/auth/setup", &[], Some(body(CODE))).await;
    assert_eq!(
        s,
        StatusCode::TOO_MANY_REQUESTS,
        "even the right code waits"
    );
    assert!(h.get(header::RETRY_AFTER).is_some());
}

#[tokio::test]
async fn setup_keeps_configured_host() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, false).await;
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        &[],
        Some(json!({ "code": CODE, "username": "admin", "password": PW })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(state.info.bound_host(), "0.0.0.0", "configured host");
}

#[tokio::test]
async fn desktop_app_session_works_before_setup() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, false).await;
    let (token, _) = core_auth::create_session(&state.foreman_db.pool, 3600, None, None)
        .await
        .expect("session");
    let bearer = format!("Bearer {token}");
    let (s, _, b) = call(
        &app,
        "GET",
        "/api/auth/me",
        &[("authorization", &bearer)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["username"], crate::auth::LOCAL_APP_USER);
    let (s, _, b) = call(&app, "GET", "/api/printers", &[], None).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("setup_required"))
    );
}

#[tokio::test]
async fn url_tokens_scoped_session_tokens_refused() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let session = bearer_login(&app).await;
    let bearer = format!("Bearer {session}");

    // Session tokens never work in a URL.
    for uri in [
        format!("/api/printers?token={session}"),
        format!("/api/printers/999/snapshot?token={session}"),
        format!("/ws/events?token={session}"),
    ] {
        let (s, _, _) = call(&app, "GET", &uri, &[], None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
    }

    // Only snapshot / download / WebSocket paths can get a URL token.
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/url-token",
        &[("authorization", &bearer)],
        Some(json!({ "path": "/api/printers" })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, b) = call(
        &app,
        "POST",
        "/api/auth/url-token",
        &[("authorization", &bearer)],
        Some(json!({ "path": "/api/printers/999/snapshot?t=1" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["expires_in"], 60);
    let url_token = b["token"].as_str().expect("token").to_owned();

    let (s, _, _) = call(
        &app,
        "GET",
        &format!("/api/printers/999/snapshot?t=2&token={url_token}"),
        &[],
        None,
    )
    .await;
    assert_ne!(s, StatusCode::UNAUTHORIZED, "valid for its own path");
    for uri in [
        format!("/api/printers/998/snapshot?token={url_token}"),
        format!("/api/printers?token={url_token}"),
        format!("/ws/events?token={url_token}"),
    ] {
        let (s, _, _) = call(&app, "GET", &uri, &[], None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

fn multipart(fields: &[(&str, &str)], file: (&str, &[u8])) -> (String, Vec<u8>) {
    let b = "foremanTestBoundary";
    let mut body = Vec::new();
    for (k, v) in fields {
        body.extend(
            format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").bytes(),
        );
    }
    body.extend(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n",
            file.0
        )
        .bytes(),
    );
    body.extend_from_slice(file.1);
    body.extend(format!("\r\n--{b}--\r\n").bytes());
    (format!("multipart/form-data; boundary={b}"), body)
}

async fn raw(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let res = app.clone().oneshot(req).await.expect("response");
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 24)
        .await
        .expect("body");
    (status, headers, bytes.to_vec())
}

#[tokio::test]
async fn octoprint_upload_with_api_key_lands_in_slicer_inbox() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let (_, key) = core_auth::create_api_key(&state.foreman_db.pool, "OrcaSlicer")
        .await
        .expect("key");
    let gcode = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../foreman-core/tests/fixtures/library/orca_2.3.0.gcode"),
    )
    .expect("fixture");

    // Orca's "Test" button: GET /api/version with X-Api-Key.
    let (s, _, _) = call(&app, "GET", "/api/version", &[], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, v) = call(&app, "GET", "/api/version", &[("x-api-key", &key)], None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["api"].is_string());
    assert!(v["text"].as_str().unwrap_or("").starts_with("OctoPrint"));

    // Orca's upload: POST /api/files/local, fields print + path, then the file.
    let send = |print: &'static str| {
        let (ct, body) = multipart(
            &[("print", print), ("path", "")],
            ("LED carrier.gcode", &gcode),
        );
        Request::builder()
            .method("POST")
            .uri("/api/files/local")
            .header("x-api-key", &key)
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .expect("request")
    };
    let (s, h, body) = raw(&app, send("false")).await;
    assert_eq!(s, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let v: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["done"], true);
    assert_eq!(v["files"]["local"]["origin"], "local");
    assert_eq!(
        v["files"]["local"]["path"],
        "Slicer inbox/LED carrier.gcode"
    );
    assert!(h.get(header::LOCATION).is_some());
    // "Allow print from slicer" is off by default: print=true only stores the file.
    let (s, _, _) = raw(&app, send("true")).await;
    assert_eq!(s, StatusCode::CREATED);
    let board = foreman_core::repo::queue::list_board(&state.foreman_db.pool)
        .await
        .expect("board");
    assert!(board.is_empty(), "nothing queued while the gate is off");
    // Turned on, a shared key still only fills the Library: it names no printer.
    foreman_core::repo::setting::set(
        &state.foreman_db.pool,
        crate::api::library::SETTING_ALLOW_SLICER_PRINT,
        "true",
    )
    .await
    .expect("setting");
    let (s, _, _) = raw(&app, send("true")).await;
    assert_eq!(s, StatusCode::CREATED);
    let board = foreman_core::repo::queue::list_board(&state.foreman_db.pool)
        .await
        .expect("board");
    assert!(board.is_empty(), "a Library-only key queues nothing");

    // Without a key the upload is refused.
    let (ct, body) = multipart(&[], ("x.gcode", b"G28\n"));
    let req = Request::builder()
        .method("POST")
        .uri("/api/files/local")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .expect("request");
    assert_eq!(raw(&app, req).await.0, StatusCode::UNAUTHORIZED);

    // It shows up in the Library with parsed facts and a thumbnail.
    let (s, _, list) = call(
        &app,
        "GET",
        "/api/library?path=Slicer%20inbox",
        &[("x-api-key", &key)],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let entries = list["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 3, "later uploads kept as copies");
    let id = entries[0]["id"].as_i64().expect("id");
    let thumb_url = entries[0]["thumb_url"]
        .as_str()
        .expect("thumb url")
        .to_owned();
    let (_, _, d) = call(
        &app,
        "GET",
        &format!("/api/library/files/{id}"),
        &[("x-api-key", &key)],
        None,
    )
    .await;
    assert_eq!(d["meta"]["slicer"], "OrcaSlicer");
    assert_eq!(d["meta"]["printer_settings_id"], "Voron 0.2 0.4 nozzle");
    assert_eq!(d["meta"]["tools"][0]["material"], "ASA");
    let req = Request::builder()
        .uri(&thumb_url)
        .header("x-api-key", &key)
        .body(Body::empty())
        .expect("request");
    let (s, h, png) = raw(&app, req).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert!(png.starts_with(b"\x89PNG"));
}

#[tokio::test]
async fn library_rest_basics() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, _) = app(&dir, true).await;
    let bearer = format!("Bearer {}", bearer_login(&app).await);
    let auth = [("authorization", bearer.as_str())];

    let (s, _, folder) = call(
        &app,
        "POST",
        "/api/library/folders",
        &auth,
        Some(json!({ "path": "", "name": "Calibration" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let (ct, body) = multipart(
        &[],
        (
            "cube.gcode",
            b"; generated by PrusaSlicer 2.9.7 on x\nG28\n",
        ),
    );
    let req = Request::builder()
        .method("POST")
        .uri("/api/library/upload?path=Calibration")
        .header("authorization", &bearer)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .expect("request");
    let (s, _, body) = raw(&app, req).await;
    assert_eq!(s, StatusCode::CREATED);
    let up: Value = serde_json::from_slice(&body).expect("json");
    let file_id = up["entries"][0]["id"].as_i64().expect("id");

    let (s, _, e) = call(
        &app,
        "PATCH",
        &format!("/api/library/entries/{file_id}"),
        &auth,
        Some(json!({ "name": "cube 20mm.gcode", "starred": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (e["path"].as_str(), e["starred"].as_bool()),
        (Some("Calibration/cube 20mm.gcode"), Some(true))
    );
    let (s, _, _) = call(
        &app,
        "PATCH",
        &format!("/api/library/entries/{file_id}"),
        &auth,
        Some(json!({ "name": "../x" })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let folder_id = folder["id"].as_i64().expect("id");
    let (s, _, _) = call(
        &app,
        "DELETE",
        &format!("/api/library/entries/{folder_id}"),
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, root) = call(&app, "GET", "/api/library", &auth, None).await;
    assert_eq!(root["entries"].as_array().map(Vec::len), Some(0));
    let (_, _, trash) = call(&app, "GET", "/api/library/trash", &auth, None).await;
    assert_eq!(trash["purge_after_days"], 30);
    assert_eq!(trash["entries"].as_array().map(Vec::len), Some(1));
    let (s, _, _) = call(
        &app,
        "POST",
        &format!("/api/library/entries/{folder_id}/restore"),
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, inside) = call(&app, "GET", "/api/library?path=Calibration", &auth, None).await;
    assert_eq!(inside["entries"][0]["name"], "cube 20mm.gcode");

    let (s, _, _) = call(
        &app,
        "PUT",
        "/api/settings/library",
        &auth,
        Some(json!({ "trash_days": 7 })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, v) = call(&app, "GET", "/api/settings/library", &auth, None).await;
    assert_eq!(v["trash_days"], 7);
    assert_eq!(v["allow_slicer_print"], false, "off by default");
    let (s, _, v) = call(
        &app,
        "PUT",
        "/api/settings/library",
        &auth,
        Some(json!({ "allow_slicer_print": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["allow_slicer_print"], true);
    assert_eq!(v["trash_days"], 7, "partial update keeps trash_days");
}

#[tokio::test]
async fn printer_slicer_url_records_the_last_upload() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let bearer = format!("Bearer {}", bearer_login(&app).await);
    let auth = [("authorization", bearer.as_str())];
    sqlx::query(
        "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
         VALUES (3, 'Sim', 'moonraker', '[]', 'x', 'x')",
    )
    .execute(&state.foreman_db.pool)
    .await
    .expect("printer");
    let (s, _, k) = call(
        &app,
        "POST",
        "/api/auth/api-keys",
        &auth,
        Some(json!({ "name": "Slicer" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{k}");
    let key = k["secret"].as_str().expect("secret").to_owned();

    let (s, _, v) = call(&app, "GET", "/api/slicers", &auth, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["printers"][0]["key"], Value::Null);
    assert_eq!(v["printers"][0]["last_upload"], Value::Null);
    assert!(!v.to_string().contains(&key));

    let upload = |url: &str, key: &str| {
        let (ct, body) = multipart(&[("print", "true")], ("benchy.gcode", b"G28\n"));
        Request::builder()
            .method("POST")
            .uri(url)
            .header("x-api-key", key)
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .expect("request")
    };
    // The per-printer URL needs the key like the rest of the API.
    let (s, _, _) = raw(&app, upload("/slicer/3/api/files/local", "fmk_wrong")).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = call(&app, "GET", "/slicer/3/api/version", &[], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = call(
        &app,
        "GET",
        "/slicer/3/api/version",
        &[("x-api-key", key.as_str())],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = raw(&app, upload("/slicer/99/api/files/local", &key)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // "Allow print from slicer" is off: stored, and the status says why.
    let (s, _, _) = raw(&app, upload("/slicer/3/api/files/local", &key)).await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, _, v) = call(&app, "GET", "/api/slicers", &auth, None).await;
    let last = &v["printers"][0]["last_upload"];
    assert_eq!(last["file"], "benchy.gcode");
    assert_eq!(last["queued"], false);
    assert!(last["at"].as_str().is_some());
    assert!(
        last["note"]
            .as_str()
            .unwrap_or("")
            .contains("Allow print from slicer"),
        "{last}"
    );

    // Deleting the printer forgets it: the id can be reused.
    let (s, _, _) = call(&app, "DELETE", "/api/printers/3", &auth, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let left = foreman_core::repo::setting::get(&state.foreman_db.pool, "slicer.last_upload.3")
        .await
        .expect("q");
    assert_eq!(left.as_deref(), Some(""));
}

#[tokio::test]
async fn printer_key_picks_the_printer_on_the_one_url() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let bearer = format!("Bearer {}", bearer_login(&app).await);
    let auth = [("authorization", bearer.as_str())];
    for (id, name) in [(3, "Sim"), (4, "Other")] {
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
             VALUES (?, ?, 'moonraker', '[]', 'x', 'x')",
        )
        .bind(id)
        .bind(name)
        .execute(&state.foreman_db.pool)
        .await
        .expect("printer");
    }
    foreman_core::repo::setting::set(
        &state.foreman_db.pool,
        crate::api::library::SETTING_ALLOW_SLICER_PRINT,
        "true",
    )
    .await
    .expect("setting");

    let (s, _, k) = call(&app, "POST", "/api/slicers/3/key", &auth, None).await;
    assert_eq!(s, StatusCode::CREATED, "{k}");
    assert_eq!(k["key"]["printer_id"], 3);
    let old = k["secret"].as_str().expect("secret").to_owned();
    let (s, _, k) = call(&app, "POST", "/api/slicers/3/key", &auth, None).await;
    assert_eq!(s, StatusCode::CREATED, "{k}");
    let key = k["secret"].as_str().expect("secret").to_owned();
    let (s, _, _) = call(&app, "POST", "/api/slicers/99/key", &auth, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, v) = call(&app, "GET", "/api/slicers", &auth, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["printers"][0]["key"]["prefix"], k["key"]["prefix"]);
    assert_eq!(v["printers"][1]["key"], Value::Null);
    assert!(!v.to_string().contains(&key));

    // Regenerating ended the old key.
    let version = |key: String| {
        let app = &app;
        async move {
            call(app, "GET", "/api/version", &[("x-api-key", &key)], None)
                .await
                .0
        }
    };
    assert_eq!(version(old).await, StatusCode::UNAUTHORIZED);
    assert_eq!(version(key.clone()).await, StatusCode::OK);

    // It is an upload key only: not the API, not minting keys, not MCP.
    let with_key = [("x-api-key", key.as_str())];
    for (method, path) in [
        ("GET", "/api/printers"),
        ("DELETE", "/api/printers/3"),
        ("GET", "/api/slicers"),
        ("POST", "/api/slicers/4/key"),
    ] {
        let (s, _, v) = call(&app, method, path, &with_key, None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{method} {path}: {v}");
    }
    let (s, _, _) = call(
        &app,
        "POST",
        "/mcp",
        &with_key,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let upload = |url: &str| {
        let (ct, body) = multipart(&[("print", "true")], ("benchy.gcode", b"G28\n"));
        Request::builder()
            .method("POST")
            .uri(url)
            .header("x-api-key", &key)
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .expect("request")
    };
    // Another printer's old URL refuses it rather than printing somewhere unexpected.
    let (s, _, _) = raw(&app, upload("/slicer/4/api/files/local")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, body) = raw(&app, upload("/api/files/local")).await;
    assert_eq!(s, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let board = foreman_core::repo::queue::list_board(&state.foreman_db.pool)
        .await
        .expect("board");
    assert_eq!(board.len(), 1);
    assert_eq!(board[0].printer_id, Some(3));
    assert_eq!(board[0].source, foreman_core::domain::QueueSource::Slicer);
    let (_, _, v) = call(&app, "GET", "/api/slicers", &auth, None).await;
    assert_eq!(v["printers"][0]["last_upload"]["file"], "benchy.gcode");
    assert_eq!(v["printers"][0]["last_upload"]["queued"], true);

    // The key goes with its printer: the id can be reused.
    let (s, _, _) = call(&app, "DELETE", "/api/printers/3", &auth, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(version(key).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn jobs_history_and_stats_rest() {
    use foreman_core::{
        domain::{JobEnd, JobTool},
        repo::job::{self, JobClose, NewJob},
    };
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let bearer = format!("Bearer {}", bearer_login(&app).await);
    let auth = [("authorization", bearer.as_str())];
    let pool = &state.foreman_db.pool;
    sqlx::query(
        "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
         VALUES (1, 'HellV0', 'moonraker', '[]', 'x', 'x')",
    )
    .execute(pool)
    .await
    .expect("printer");
    let tool = JobTool {
        material: Some("ASA".into()),
        grams_planned: Some(4.2),
        grams_used: Some(4.2),
        spool_id: Some(3),
        ..Default::default()
    };
    let j = job::open(
        pool,
        &NewJob {
            printer_id: 1,
            printer_name: "HellV0".into(),
            file_name: "cube.gcode".into(),
            usage_reporter: "foreman".into(),
            tools: vec![tool.clone()],
            ..Default::default()
        },
    )
    .await
    .expect("open");
    job::close(
        pool,
        j.id,
        &JobClose {
            end: JobEnd::Complete,
            duration_secs: Some(1800),
            error: None,
            outcome: None,
            tools: vec![tool],
            progress_confirmed: None,
            outcome_confirmed: None,
        },
    )
    .await
    .expect("close");

    let (s, _, v) = call(
        &app,
        "GET",
        "/api/jobs?outcome=unrated&material=asa",
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["total"], 1);
    assert_eq!(v["jobs"][0]["file_name"], "cube.gcode");
    assert_eq!(v["jobs"][0]["end"], "complete");
    let (s, _, _) = call(&app, "GET", "/api/jobs?outcome=nope", &auth, None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = call(&app, "GET", "/api/jobs?from=yesterday", &auth, None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let path = format!("/api/jobs/{}", j.id);
    let (s, _, v) = call(
        &app,
        "PATCH",
        &path,
        &auth,
        Some(json!({ "outcome": "failed", "fail_reason": "adhesion" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["outcome"], "failed");
    assert_eq!(v["fail_reason"], "adhesion");

    let (s, _, v) = call(&app, "GET", "/api/jobs/stats", &auth, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["jobs"], 1);
    assert_eq!(v["failed"], 1);
    assert_eq!(v["hours"], 0.5);
    assert_eq!(v["by_material"][0]["key"], "ASA");
    assert_eq!(v["by_spool"][0]["spool_id"], 3);
    assert_eq!(v["printers"][0]["failure_rate"], 1.0);

    // Correcting the duration to unknown takes its hours out of stats and maintenance.
    let dur = format!("{path}/duration");
    let hours = || async {
        foreman_core::repo::maintenance::counters(pool, 1, None)
            .await
            .expect("counters")
            .hours
    };
    assert_eq!(hours().await, 0.5);
    for bad in [json!({}), json!({ "duration_secs": -1 })] {
        let (s, _, _) = call(&app, "PUT", &dur, &auth, Some(bad)).await;
        assert!(s.is_client_error(), "{s}");
    }
    assert_eq!(hours().await, 0.5, "a refused correction changes nothing");
    let body = json!({ "duration_secs": null });
    let (s, _, v) = call(&app, "PUT", &dur, &auth, Some(body)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["duration_secs"], Value::Null);
    assert_eq!(hours().await, 0.0);
    let (_, _, v) = call(&app, "GET", "/api/jobs/stats", &auth, None).await;
    assert_eq!(v["hours"], 0.0);

    let (s, _, _) = call(&app, "DELETE", &path, &auth, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = call(&app, "GET", &path, &auth, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // Unauthenticated is refused.
    let (s, _, _) = call(&app, "GET", "/api/jobs", &[], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}
