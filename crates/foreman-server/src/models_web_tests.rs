//! Models tab against fake MakerWorld/Printables servers: import end to end (link minted
//! with the account's token, file in `Library/Models/MakerWorld/<title>/`, provenance,
//! daily count), dedupe, the limit refusal (wait + Attention item), image proxy rules,
//! links. No live site is called.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::IntoResponse,
    Router,
};
use foreman_core::{
    events::TransferState,
    models_web::{
        http::WebClient, images::ImageProxy, makerworld::MakerWorld, printables::Printables,
    },
    repo::bambu_account,
};
use serde_json::{json, Value};

use crate::{
    auth_api_tests::app,
    build_router,
    models_web::ModelsWeb,
    spools_tests::{call, login},
    state::AppState,
};

type Routes = Arc<HashMap<String, (u16, Vec<u8>)>>;

#[derive(Default)]
struct Seen {
    auth: Mutex<Vec<(String, String)>>,
}

async fn answer(
    State((routes, seen)): State<(Routes, Arc<Seen>)>,
    uri: Uri,
    headers: HeaderMap,
) -> impl IntoResponse {
    if let Some(a) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        seen.auth
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((uri.path().to_owned(), a.to_owned()));
    }
    match routes.get(uri.path()) {
        Some((s, b)) => (
            StatusCode::from_u16(*s).unwrap_or(StatusCode::OK),
            b.clone(),
        ),
        None => (StatusCode::NOT_FOUND, b"no route".to_vec()),
    }
}

async fn serve(routes: HashMap<String, (u16, Vec<u8>)>) -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let app = Router::new()
        .fallback(answer)
        .with_state((Arc::new(routes), Arc::clone(&seen)));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = l.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(l, app).await;
    });
    (format!("http://{addr}"), seen)
}

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../foreman-core/src/models_web/fixtures")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A fake MakerWorld whose download link (shape A) answers `download` and points at a
/// file server serving a small zip.
async fn fake_makerworld(download_status: u16) -> (String, Arc<Seen>) {
    let mut files = HashMap::new();
    files.insert(
        "/file.3mf".to_owned(),
        (
            200,
            b"PK\x03\x04 not a real project but a zip header".to_vec(),
        ),
    );
    let (file_base, _) = serve(files).await;
    let mut api = HashMap::new();
    api.insert(
        "/design-service/design/438261".to_owned(),
        (200, fixture("mw_detail.json")),
    );
    let link = json!({ "name": "Cable clips (A1 mini without AMS).3mf", "url": format!("{file_base}/file.3mf") });
    let body = if download_status == 200 {
        link.to_string().into_bytes()
    } else {
        b"<html>captcha</html>".to_vec()
    };
    api.insert(
        "/design-service/instance/343656/f3mf".to_owned(),
        (download_status, body),
    );
    serve(api).await
}

async fn with_fakes(dir: &tempfile::TempDir, mw_base: &str) -> (Router, AppState) {
    let (_, mut state) = app(dir, true).await;
    let web = WebClient::new().expect("client").without_gap();
    state.models_web = Arc::new(ModelsWeb::with_sources(
        web.clone(),
        Arc::new(MakerWorld::with_base(web.clone(), mw_base)),
        Arc::new(Printables::with_endpoint(
            web.clone(),
            &format!("{mw_base}/graphql/"),
        )),
        ImageProxy::new(web, dir.path().join("img"), 1 << 20),
    ));
    let router = build_router(state.clone(), std::path::PathBuf::from("frontend/dist"));
    (router, state)
}

async fn signed_in_account(state: &AppState) -> i64 {
    let pool = &state.foreman_db.pool;
    let a = bambu_account::create(
        pool,
        "Home",
        foreman_core::bambu_cloud::Region::Global,
        "a@example.com",
    )
    .await
    .expect("account");
    let sealed = state.secrets.seal("TEST-TOKEN").expect("seal");
    bambu_account::set_token(pool, a.id, &sealed, None)
        .await
        .expect("token");
    // The MakerWorld default, as 0038 makes the signed-in shared account on an install.
    bambu_account::set_makerworld_default(pool, Some(a.id), None)
        .await
        .expect("default");
    a.id
}

async fn wait_for(
    state: &AppState,
    id: &str,
    f: impl Fn(&foreman_core::events::TransferInfo) -> bool,
) -> foreman_core::events::TransferInfo {
    for _ in 0..200 {
        if let Some(t) = state.transfers.list().into_iter().find(|t| t.id == id) {
            if f(&t) {
                return t;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "transfer {id} never reached the state: {:?}",
        state.transfers.list()
    );
}

#[tokio::test]
async fn makerworld_import_end_to_end() {
    let dir = tempfile::TempDir::new().expect("tmp");
    let (mw, seen) = fake_makerworld(200).await;
    let (app, state) = with_fakes(&dir, &mw).await;
    let auth = login(&app).await;
    let req = json!({ "site": "makerworld", "model_id": "438261", "variant_ids": [] });

    // No Bambu account yet: the UI shows the inline sign-in (W6).
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &auth,
        Some(req.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    assert_eq!(b["code"], "needs_sign_in");

    let account = signed_in_account(&state).await;
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &auth,
        Some(req.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    assert_eq!(b["outcome"], "started");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    let t = wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_eq!(t.state, TransferState::Done, "{t:?}");
    assert_eq!(
        t.dest_path,
        "Models/MakerWorld/Cable clips (A1, A1 mini without AMS)/Cable clips (A1 mini without AMS).3mf"
    );
    assert_eq!(t.mode, "import");

    // The link was minted with the account's token; the token never shows in answers.
    let auth_seen = seen.auth.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert!(auth_seen
        .iter()
        .any(|(p, a)| p.ends_with("/f3mf") && a == "Bearer TEST-TOKEN"));
    assert!(!b.to_string().contains("TEST-TOKEN"));

    // Provenance on the Library file (W8).
    let entry = state
        .library
        .find(&t.dest_path)
        .await
        .expect("find")
        .expect("in the Library");
    let (s, src) = call(
        &app,
        "GET",
        &format!("/api/library/files/{}/source", entry.id),
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(src["site"], "makerworld");
    assert_eq!(src["remote_variant_id"], "343656");
    assert_eq!(src["licence_code"], "SDFL");
    assert_eq!(src["licence"]["commercial"], false);

    // Counted once for today.
    let (_, usage) = call(&app, "GET", "/api/models-web/makerworld/usage", &auth, None).await;
    assert_eq!(usage[0]["account_id"], account);
    assert_eq!(usage[0]["today"], 1);
    assert_eq!(usage[0]["limit"], Value::Null);

    // Same profile again: Open instead (dedupe).
    let (s, b) = call(&app, "POST", "/api/models-web/import", &auth, Some(req)).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["outcome"], "already_in_library");
    assert_eq!(b["entries"][0]["entry_id"], entry.id);

    // The detail marks it, and its pictures go through the proxy.
    let (s, d) = call(
        &app,
        "GET",
        "/api/models-web/model/makerworld/438261",
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(d["card"]["in_library"], true);
    assert!(d["variants"][0]["imported_at"].is_string());
    assert!(d["images"][0]
        .as_str()
        .is_some_and(|u| u.starts_with("/api/models-web/img?u=https")));

    // A profile that is not this model's is refused.
    let (s, _) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &auth,
        Some(json!({ "site": "makerworld", "model_id": "438261", "variant_ids": ["1"] })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_limit_refusal_waits_and_raises_attention() {
    let dir = tempfile::TempDir::new().expect("tmp");
    let (mw, _) = fake_makerworld(418).await;
    let (app, state) = with_fakes(&dir, &mw).await;
    let auth = login(&app).await;
    let account = signed_in_account(&state).await;
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &auth,
        Some(json!({ "site": "makerworld", "model_id": "438261" })),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    let t = wait_for(&state, &id, |t| {
        t.note
            .as_deref()
            .is_some_and(|n| n.starts_with("Waiting for MakerWorld limit"))
    })
    .await;
    assert_eq!(t.state, TransferState::Queued);

    let items = foreman_core::repo::attention::list_active(&state.foreman_db.pool)
        .await
        .expect("items");
    assert!(
        items
            .iter()
            .any(|i| i.kind == format!("makerworld_limit:{account}")),
        "{items:?}"
    );
    let (_, usage) = call(&app, "GET", "/api/models-web/makerworld/usage", &auth, None).await;
    assert!(usage[0]["blocked_until"].is_string(), "{usage}");
    // Nothing counted, nothing half-written: the limit stays empty (0 seen today).
    assert_eq!(usage[0]["limit"], Value::Null);

    // Cancel from the transfer list stops the waiting job.
    let c = state.transfers.cancel(&id).expect("cancel");
    assert_eq!(c.state, TransferState::Cancelled);
    let lib_models = state.library.list("Models").await.expect("list");
    assert!(lib_models.is_empty(), "{lib_models:?}");
}

/// An Attention item about a personal account (here its MakerWorld limit) is seen only by
/// its owner: list, count and dismiss. Shared-account items stay visible to everyone.
#[tokio::test]
async fn a_personal_accounts_item_is_for_its_owner_only() {
    use foreman_core::{permissions::Role, repo::attention};

    use crate::route_perms_tests::person;

    let dir = tempfile::TempDir::new().expect("tmp");
    let (mw, _) = fake_makerworld(418).await;
    let (app, state) = with_fakes(&dir, &mw).await;
    let pool = &state.foreman_db.pool;
    let owner = login(&app).await;
    let (ann_id, ann) = person(&state, "ann", Role::Operator).await;
    let ann = format!("Bearer {ann}");
    let (_, bob) = person(&state, "bob", Role::Operator).await;
    let bob = format!("Bearer {bob}");
    let mine = bambu_account::create_owned(
        pool,
        Some(ann_id),
        "Ann",
        foreman_core::bambu_cloud::Region::Global,
        "ann@example.com",
    )
    .await
    .expect("account");
    let sealed = state.secrets.seal("ANN-TOKEN").expect("seal");
    bambu_account::set_token(pool, mine.id, &sealed, None)
        .await
        .expect("token");
    // A shared-account item, as today: everyone sees it.
    attention::raise(pool, None, "bambu_auth:999", "Shared account", None)
        .await
        .expect("raise")
        .expect("raised");

    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(json!({ "site": "makerworld", "model_id": "438261" })),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    wait_for(&state, &id, |t| {
        t.note
            .as_deref()
            .is_some_and(|n| n.starts_with("Waiting for MakerWorld limit"))
    })
    .await;
    let kind = format!("makerworld_limit:{}", mine.id);

    let kinds = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| i["kind"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (_, b) = call(&app, "GET", "/api/attention", &ann, None).await;
    assert!(kinds(&b).contains(&kind), "{b}");
    assert!(kinds(&b).contains(&"bambu_auth:999".to_owned()), "{b}");
    let item = b
        .as_array()
        .and_then(|a| a.iter().find(|i| i["kind"] == kind.as_str()))
        .expect("ann's item");
    assert_eq!(item["user_id"].as_i64(), Some(ann_id));
    let item_id = item["id"].as_i64().expect("id");
    for other in [&bob, &owner] {
        let (_, b) = call(&app, "GET", "/api/attention", other, None).await;
        assert!(!kinds(&b).contains(&kind), "{b}");
        assert!(kinds(&b).contains(&"bambu_auth:999".to_owned()), "{b}");
        let (_, c) = call(&app, "GET", "/api/attention/count", other, None).await;
        assert_eq!(c["count"], 1, "{c}");
        let (s, _) = call(
            &app,
            "POST",
            &format!("/api/attention/{item_id}/dismiss"),
            other,
            None,
        )
        .await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }
    let (_, c) = call(&app, "GET", "/api/attention/count", &ann, None).await;
    assert_eq!(c["count"], 2, "{c}");
    let (s, _) = call(
        &app,
        "POST",
        &format!("/api/attention/{item_id}/dismiss"),
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    state.transfers.cancel(&id).expect("cancel");
}

#[tokio::test]
async fn links_images_and_settings() {
    let dir = tempfile::TempDir::new().expect("tmp");
    let (mw, _) = fake_makerworld(200).await;
    let (app, state) = with_fakes(&dir, &mw).await;
    let auth = login(&app).await;

    let (s, p) = call(
        &app,
        "POST",
        "/api/models-web/resolve-url",
        &auth,
        Some(json!({ "url": "https://makerworld.com/en/models/438261-cable#profileId-70192642" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (p["site"].as_str(), p["model_id"].as_str()),
        (Some("makerworld"), Some("438261"))
    );
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/resolve-url",
        &auth,
        Some(json!({ "url": "https://thingiverse.com/thing:1" })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(b["error"], "Foreman can't open links from this site yet.");

    // The proxy fetches only from the sites' CDNs.
    let (s, _) = call(
        &app,
        "GET",
        "/api/models-web/img?u=http%3A%2F%2F127.0.0.1%3A1%2Fx.png",
        &auth,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Sites need sign-in to be listed; unknown sites are refused.
    let (s, sites) = call(&app, "GET", "/api/models-web/sites", &auth, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(sites.as_array().map(Vec::len), Some(2));
    let (s, _) = call(&app, "GET", "/api/models-web/sites", "", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&app, "GET", "/api/models-web/home/thingiverse", &auth, None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Per-account MakerWorld settings.
    let a = signed_in_account(&state).await;
    let (s, v) = call(
        &app,
        "PUT",
        &format!("/api/bambu/accounts/{a}/makerworld"),
        &auth,
        Some(json!({ "use_for_makerworld": true, "daily_limit": 25 })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (
            v["makerworld_use"].as_bool(),
            v["makerworld_daily_limit"].as_i64()
        ),
        (Some(true), Some(25))
    );
    let (_, v) = call(
        &app,
        "PUT",
        &format!("/api/bambu/accounts/{a}/makerworld"),
        &auth,
        Some(json!({ "daily_limit": null })),
    )
    .await;
    assert_eq!(
        (
            v["makerworld_use"].as_bool(),
            v["makerworld_daily_limit"].as_i64()
        ),
        (Some(true), None)
    );
    assert!(!v.to_string().contains("TEST-TOKEN"));
}

/// Per-person Bambu accounts: each person's lists and imports use only their own token;
/// nobody else (the owner included) can see or touch another person's account; people
/// without one use the MakerWorld default an admin designated (shared, or the admin's own).
#[tokio::test]
async fn personal_accounts_and_my_makerworld() {
    use foreman_core::permissions::Role;

    use crate::route_perms_tests::person;

    let dir = tempfile::TempDir::new().expect("tmp");
    let (file_base, _) = serve(HashMap::from([(
        "/file.3mf".to_owned(),
        (200, b"PK\x03\x04 zip".to_vec()),
    )]))
    .await;
    let link = json!({ "name": "clip.3mf", "url": format!("{file_base}/file.3mf") });
    let (mw, seen) = serve(HashMap::from([
        (
            "/design-service/design/438261".to_owned(),
            (200, fixture("mw_detail.json")),
        ),
        (
            "/design-service/instance/343656/f3mf".to_owned(),
            (200, link.to_string().into_bytes()),
        ),
        (
            "/design-service/my/favorites/listlite".to_owned(),
            (200, fixture("mw_my_collections.json")),
        ),
        (
            "/design-service/favorites/1001/designs".to_owned(),
            (200, fixture("mw_my_collection_designs.json")),
        ),
        (
            "/design-service/my/design/like".to_owned(),
            (200, fixture("mw_my_liked.json")),
        ),
        (
            "/design-service/my/favorites/download/designs".to_owned(),
            (200, fixture("mw_my_downloaded.json")),
        ),
    ]))
    .await;
    let (app, state) = with_fakes(&dir, &mw).await;
    let pool = &state.foreman_db.pool;
    let owner = login(&app).await;
    let shared = signed_in_account(&state).await;
    bambu_account::set_makerworld_default(pool, None, None)
        .await
        .expect("no default yet");
    let (_, ann) = person(&state, "ann", Role::Operator).await;
    let ann = format!("Bearer {ann}");
    let (_, bob) = person(&state, "bob", Role::Operator).await;
    let bob = format!("Bearer {bob}");
    let auth_on = |path: &str| -> Vec<String> {
        seen.auth
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, a)| a.clone())
            .collect()
    };

    // No own account: personal lists never fall back to the shared one.
    let (s, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/liked",
        &ann,
        None,
    )
    .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::CONFLICT, Some("no_own_account")),
        "{b}"
    );

    // Ann adds her own account; it is signed out until she signs in.
    let (s, b) = call(
        &app,
        "POST",
        "/api/me/bambu/accounts",
        &ann,
        Some(json!({ "label": "Ann", "region": "global", "email": "ann@example.com" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let mine = b["id"].as_i64().expect("id");
    let (s, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/liked",
        &ann,
        None,
    )
    .await;
    assert_eq!(b["code"], "own_account_signed_out", "{s} {b}");
    let sealed = state.secrets.seal("ANN-TOKEN").expect("seal");
    bambu_account::set_token(pool, mine, &sealed, None)
        .await
        .expect("token");

    // Her lists, with her token only.
    let (s, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/liked",
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["items"].as_array().map(Vec::len), Some(2));
    let (s, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/downloaded",
        &ann,
        None,
    )
    .await;
    assert_eq!(
        (s, b["items"].as_array().map(Vec::len)),
        (StatusCode::OK, Some(2))
    );
    let (s, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/collections",
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b[0]["is_default"], true);
    let (s, _) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/collections/1001",
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/bogus",
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for path in [
        "/design-service/my/design/like",
        "/design-service/my/favorites/download/designs",
        "/design-service/my/favorites/listlite",
        "/design-service/favorites/1001/designs",
    ] {
        assert_eq!(auth_on(path), vec!["Bearer ANN-TOKEN".to_owned()], "{path}");
    }

    // Her account is hers: not in the shared list, and the owner can't touch it.
    let (_, b) = call(&app, "GET", "/api/bambu/accounts", &owner, None).await;
    assert_eq!(b.as_array().map(Vec::len), Some(1), "{b}");
    assert_eq!(b[0]["id"].as_i64(), Some(shared));
    let (_, b) = call(&app, "GET", "/api/me/bambu/accounts", &ann, None).await;
    assert_eq!(b.as_array().map(Vec::len), Some(1));
    assert!(!b.to_string().contains("ANN-TOKEN"));
    for (m, uri) in [
        ("DELETE", format!("/api/bambu/accounts/{mine}")),
        ("DELETE", format!("/api/me/bambu/accounts/{mine}")),
        ("PUT", format!("/api/me/bambu/accounts/{mine}/makerworld")),
    ] {
        let (s, _) = call(&app, m, &uri, &owner, Some(json!({}))).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {uri}");
    }
    let (s, _) = call(
        &app,
        "GET",
        &format!("/api/bambu/accounts/{mine}/devices"),
        &owner,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // Ann can't use the shared account's admin routes either (no Manage printers).
    let (s, _) = call(
        &app,
        "DELETE",
        &format!("/api/me/bambu/accounts/{shared}"),
        &ann,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(json!({ "site": "makerworld", "model_id": "438261", "account_id": shared + 1000 })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Ann's import downloads with her own token.
    let req = json!({ "site": "makerworld", "model_id": "438261" });
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(req.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    let t = wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_eq!(t.state, TransferState::Done, "{t:?}");
    assert_eq!(
        auth_on("/design-service/instance/343656/f3mf"),
        vec!["Bearer ANN-TOKEN".to_owned()]
    );
    let (_, b) = call(&app, "GET", "/api/models-web/makerworld/usage", &ann, None).await;
    assert_eq!(b[0]["own"], true, "{b}");
    assert_eq!(b[0]["today"], 1);
    assert_eq!(
        b.as_array().map(Vec::len),
        Some(1),
        "own only, no default: {b}"
    );

    // Bob has none, and no default is designated: he is asked to sign in.
    let again = json!({ "site": "makerworld", "model_id": "438261", "again": true });
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &bob,
        Some(again.clone()),
    )
    .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::CONFLICT, Some("needs_sign_in")),
        "{b}"
    );
    let (_, b) = call(&app, "GET", "/api/models-web/makerworld/usage", &bob, None).await;
    assert_eq!(b.as_array().map(Vec::len), Some(0), "{b}");

    // Only an admin picks the default; the choices are the shared accounts and their own.
    let pick = |id: Option<i64>| json!({ "makerworld_default": id });
    let (s, _) = call(
        &app,
        "PUT",
        "/api/settings/models-web",
        &bob,
        Some(pick(Some(shared))),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (_, b) = call(&app, "GET", "/api/settings/models-web", &bob, None).await;
    assert!(b["makerworld_default"].is_null(), "{b}");
    assert_eq!(b["makerworld_choices"].as_array().map(Vec::len), Some(0));
    let (_, b) = call(&app, "GET", "/api/settings/models-web", &owner, None).await;
    assert_eq!(
        b["makerworld_choices"].as_array().map(Vec::len),
        Some(1),
        "{b}"
    );
    // Ann's personal account is not the owner's to offer.
    let (s, _) = call(
        &app,
        "PUT",
        "/api/settings/models-web",
        &owner,
        Some(pick(Some(mine))),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, b) = call(
        &app,
        "PUT",
        "/api/settings/models-web",
        &owner,
        Some(pick(Some(shared))),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["makerworld_default"]["account_id"].as_i64(), Some(shared));
    assert_eq!(b["makerworld_default"]["personal"], false);
    assert!(!b.to_string().contains("TEST-TOKEN"));

    // Bob now imports through the shared default.
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &bob,
        Some(again.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_eq!(
        auth_on("/design-service/instance/343656/f3mf")
            .last()
            .map(String::as_str),
        Some("Bearer TEST-TOKEN")
    );
    let (_, b) = call(&app, "GET", "/api/models-web/makerworld/usage", &bob, None).await;
    assert_eq!(
        b.as_array().map(Vec::len),
        Some(1),
        "the default, never Ann's: {b}"
    );
    assert_eq!(
        (&b[0]["own"], &b[0]["is_default"]),
        (&json!(false), &json!(true))
    );
    assert!(b[0]["owner"].is_null());

    // An admin offers their own account as the default: Bob's imports count against it,
    // and usage names whose account it is.
    let (_, cat) = person(&state, "cat", Role::Admin).await;
    let cat = format!("Bearer {cat}");
    let (s, b) = call(
        &app,
        "POST",
        "/api/me/bambu/accounts",
        &cat,
        Some(json!({ "label": "Cat", "region": "global", "email": "cat@example.com" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let cats = b["id"].as_i64().expect("id");
    let sealed = state.secrets.seal("CAT-TOKEN").expect("seal");
    bambu_account::set_token(pool, cats, &sealed, None)
        .await
        .expect("cat token");
    let (s, b) = call(
        &app,
        "PUT",
        "/api/settings/models-web",
        &cat,
        Some(pick(Some(cats))),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["makerworld_default"]["personal"], true);
    assert_eq!(b["makerworld_default"]["owner"], "cat");
    assert_eq!(b["makerworld_choices"].as_array().map(Vec::len), Some(2));
    assert!(!b.to_string().contains("CAT-TOKEN"));
    let (s, b) = call(&app, "POST", "/api/models-web/import", &bob, Some(again)).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_eq!(
        auth_on("/design-service/instance/343656/f3mf")
            .last()
            .map(String::as_str),
        Some("Bearer CAT-TOKEN")
    );
    let (_, b) = call(&app, "GET", "/api/models-web/makerworld/usage", &bob, None).await;
    assert_eq!(b.as_array().map(Vec::len), Some(1), "{b}");
    assert_eq!(b[0]["account_id"].as_i64(), Some(cats));
    assert_eq!((&b[0]["owner"], &b[0]["today"]), (&json!("cat"), &json!(1)));
    // Personal lists never borrow the default.
    let (_, b) = call(
        &app,
        "GET",
        "/api/models-web/makerworld/mine/liked",
        &bob,
        None,
    )
    .await;
    assert_eq!(b["code"], "no_own_account", "{b}");

    // Clearing it: asked to sign in again.
    let (s, _) = call(
        &app,
        "PUT",
        "/api/settings/models-web",
        &owner,
        Some(pick(None)),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let again = json!({ "site": "makerworld", "model_id": "438261", "again": true });
    let (s, b) = call(&app, "POST", "/api/models-web/import", &bob, Some(again)).await;
    assert_eq!(b["code"], "needs_sign_in", "{s} {b}");
}

/// A fake Printables GraphQL API that knows one good sign-in ("GOOD") until it is
/// revoked; the download link points at a small file.
struct FakePrintables {
    file_url: String,
    revoked: std::sync::atomic::AtomicBool,
    auth: Mutex<Vec<(String, String)>>,
}

async fn printables_answer(
    State(f): State<Arc<FakePrintables>>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, Vec<u8>) {
    use std::sync::atomic::Ordering;
    let op = ["PrintablesMe", "PrintablesDetail", "PrintablesDownload"]
        .into_iter()
        .find(|op| body.contains(op))
        .unwrap_or("other");
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if let Some(a) = &auth {
        f.auth
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((op.to_owned(), a.clone()));
    }
    let good = auth.as_deref() == Some("Bearer GOOD") && !f.revoked.load(Ordering::SeqCst);
    if auth.is_some() && !good {
        return (StatusCode::UNAUTHORIZED, b"Token is invalid".to_vec());
    }
    match op {
        "PrintablesMe" if good => (
            StatusCode::OK,
            json!({ "data": { "me": { "id": "7" } } })
                .to_string()
                .into_bytes(),
        ),
        "PrintablesMe" => (
            StatusCode::UNAUTHORIZED,
            b"user_is_not_authenticated".to_vec(),
        ),
        "PrintablesDetail" => (StatusCode::OK, fixture("pr_detail.json")),
        "PrintablesDownload" if good => (
            StatusCode::OK,
            json!({ "data": { "getDownloadLink": { "ok": true, "errors": [], "output": {
                "files": [{ "id": "1760366", "link": f.file_url, "fileType": "stl" }] } } } })
            .to_string()
            .into_bytes(),
        ),
        "PrintablesDownload" => (StatusCode::OK, fixture("pr_download_turnstile.json")),
        _ => (StatusCode::NOT_FOUND, b"no route".to_vec()),
    }
}

/// A person's own Printables sign-in: checked before it is kept, never sent back, used
/// for their imports only; a refused one raises "sign in again" for that person alone,
/// and a new sign-in clears it. Without one, Printables is browse-only.
#[tokio::test]
async fn printables_sign_in_is_per_person() {
    use base64::Engine;
    use foreman_core::permissions::Role;

    use crate::route_perms_tests::person;

    let dir = tempfile::TempDir::new().expect("tmp");
    let (file_base, _) = serve(HashMap::from([(
        "/clip.stl".to_owned(),
        (200, b"solid clip\nendsolid clip\n".to_vec()),
    )]))
    .await;
    let fake = Arc::new(FakePrintables {
        file_url: format!("{file_base}/clip.stl"),
        revoked: std::sync::atomic::AtomicBool::new(false),
        auth: Mutex::new(Vec::new()),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let pr_base = format!("http://{}", l.local_addr().expect("addr"));
    let router = Router::new()
        .fallback(printables_answer)
        .with_state(Arc::clone(&fake));
    tokio::spawn(async move {
        let _ = axum::serve(l, router).await;
    });
    // with_fakes points Printables at `<base>/graphql/`.
    let (app, state) = with_fakes(&dir, &pr_base).await;
    let (ann_id, ann) = person(&state, "ann", Role::Operator).await;
    let ann = format!("Bearer {ann}");
    let (_, bob) = person(&state, "bob", Role::Operator).await;
    let bob = format!("Bearer {bob}");
    let import = json!({ "site": "printables", "model_id": "359285",
                         "variant_ids": ["stl:1760366"], "again": true });

    // Signed out: browse-only, Import asks for a sign-in.
    let (s, b) = call(&app, "GET", "/api/me/printables", &ann, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(b["sign_in"].is_null() && b["usable"] == false, "{b}");
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(import.clone()),
    )
    .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::CONFLICT, Some("needs_sign_in")),
        "{b}"
    );

    // Refused, malformed and expired tokens are not kept.
    let put = |t: &str| json!({ "token": t });
    let (s, b) = call(
        &app,
        "PUT",
        "/api/me/printables",
        &ann,
        Some(put("Bearer%20BAD")),
    )
    .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("token_rejected"))
    );
    let (s, b) = call(
        &app,
        "PUT",
        "/api/me/printables",
        &ann,
        Some(put("two words")),
    )
    .await;
    assert_eq!(b["code"], "invalid_token", "{s} {b}");
    let enc = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
    let stale = format!("{}.{}.sig", enc("{}"), enc(r#"{"exp":1700000000}"#));
    let (_, b) = call(&app, "PUT", "/api/me/printables", &ann, Some(put(&stale))).await;
    assert_eq!(b["code"], "token_expired", "{b}");
    let (_, b) = call(&app, "GET", "/api/me/printables", &ann, None).await;
    assert!(b["sign_in"].is_null(), "{b}");

    // A good one (pasted with its cookie prefix) is checked, kept and never returned.
    let (s, b) = call(
        &app,
        "PUT",
        "/api/me/printables",
        &ann,
        Some(put(" Bearer GOOD ")),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["usable"], true);
    assert!(!b.to_string().contains("GOOD"));
    let (_, b) = call(&app, "GET", "/api/me/printables", &bob, None).await;
    assert!(b["sign_in"].is_null(), "Bob has his own (none): {b}");

    // Ann's import downloads with her sign-in; Bob's still asks for one.
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(import.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    let t = wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_eq!(t.state, TransferState::Done, "{t:?}");
    let used = fake.auth.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert!(
        used.iter()
            .any(|(op, a)| op == "PrintablesDownload" && a == "Bearer GOOD"),
        "{used:?}"
    );
    let (_, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &bob,
        Some(import.clone()),
    )
    .await;
    assert_eq!(b["code"], "needs_sign_in", "{b}");

    // Printables stops accepting it: the import fails, Ann alone gets "sign in again".
    fake.revoked
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (s, b) = call(
        &app,
        "POST",
        "/api/models-web/import",
        &ann,
        Some(import.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{b}");
    let id = b["transfer"]["id"].as_str().expect("id").to_owned();
    let t = wait_for(&state, &id, |t| t.state.is_finished()).await;
    assert_ne!(t.state, TransferState::Done, "{t:?}");
    let kind = format!("printables_sign_in:{ann_id}");
    let kinds = |b: &Value| -> Vec<String> {
        b.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| i["kind"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (_, b) = call(&app, "GET", "/api/attention", &ann, None).await;
    assert!(kinds(&b).contains(&kind), "{b}");
    let (_, b) = call(&app, "GET", "/api/attention", &bob, None).await;
    assert!(!kinds(&b).contains(&kind), "{b}");
    let (_, b) = call(&app, "GET", "/api/me/printables", &ann, None).await;
    assert_eq!(b["usable"], false, "{b}");
    assert!(!b["sign_in"]["rejected_at"].is_null(), "{b}");
    let (s, b) = call(&app, "POST", "/api/models-web/import", &ann, Some(import)).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::CONFLICT, Some("printables_signed_out")),
        "{b}"
    );

    // Signing in again clears the item; signing out forgets the token.
    fake.revoked
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let (s, _) = call(&app, "PUT", "/api/me/printables", &ann, Some(put("GOOD"))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, b) = call(&app, "GET", "/api/attention", &ann, None).await;
    assert!(!kinds(&b).contains(&kind), "{b}");
    let (s, _) = call(&app, "DELETE", "/api/me/printables", &ann, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, b) = call(&app, "GET", "/api/me/printables", &ann, None).await;
    assert!(b["sign_in"].is_null(), "{b}");
}

/// Files the person downloaded by hand in the desktop app's Printables window (doc 24
/// W6d): no sign-in, a "Download all" zip unpacked, each file in the model's folder
/// with the model's source and licence, matched to its Printables file by name.
#[tokio::test]
async fn hand_downloaded_printables_files_are_imported() {
    use std::io::Write as _;

    use axum::body::Body;
    use foreman_core::permissions::Role;
    use tower::ServiceExt as _;

    use crate::route_perms_tests::person;

    let dir = tempfile::TempDir::new().expect("tmp");
    let fake = Arc::new(FakePrintables {
        file_url: "http://127.0.0.1:9/unused".into(),
        revoked: std::sync::atomic::AtomicBool::new(false),
        auth: Mutex::new(Vec::new()),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let pr_base = format!("http://{}", l.local_addr().expect("addr"));
    let router = Router::new()
        .fallback(printables_answer)
        .with_state(Arc::clone(&fake));
    tokio::spawn(async move {
        let _ = axum::serve(l, router).await;
    });
    let (app, state) = with_fakes(&dir, &pr_base).await;
    let (_, ann) = person(&state, "ann", Role::Operator).await;

    let mut zip = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut zip));
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("klamma/klamma-cable-clip-small.stl", o)
            .expect("f");
        z.write_all(b"solid small\nendsolid small\n").expect("w");
        z.start_file("klamma/notes.txt", o).expect("f");
        z.write_all(b"hello").expect("w");
        z.finish().expect("zip");
    }
    let b = "handImportBoundary";
    let mut body = Vec::new();
    body.extend(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"klamma-all.zip\"\r\n\
             Content-Type: application/zip\r\n\r\n"
        )
        .bytes(),
    );
    body.extend_from_slice(&zip);
    body.extend(format!("\r\n--{b}--\r\n").bytes());
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/models-web/printables/hand-import?model_id=359285")
        .header("authorization", format!("Bearer {ann}"))
        .header("content-type", format!("multipart/form-data; boundary={b}"))
        .body(Body::from(body))
        .expect("request");
    let res = app.clone().oneshot(req).await.expect("response");
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .expect("body");
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::CREATED, "{v}");
    let folder = v["folder"].as_str().expect("folder");
    assert!(folder.starts_with("Models/Printables/"), "{folder}");
    let entries = v["entries"].as_array().expect("entries");
    let names: Vec<&str> = entries.iter().filter_map(|e| e["name"].as_str()).collect();
    assert_eq!(names, ["klamma-cable-clip-small.stl", "notes.txt"]);

    let pool = &state.foreman_db.pool;
    let small =
        foreman_core::models_web::import::source_of(pool, entries[0]["id"].as_i64().expect("id"))
            .await
            .expect("q")
            .expect("source");
    assert!(small.remote_variant_id.starts_with("stl:"), "{small:?}");
    assert_eq!(small.remote_model_id, "359285");
    assert_eq!(small.licence_code.as_deref(), Some("CC-BY-SA"));
    let notes =
        foreman_core::models_web::import::source_of(pool, entries[1]["id"].as_i64().expect("id"))
            .await
            .expect("q")
            .expect("source");
    assert_eq!(notes.remote_variant_id, "upload:notes.txt");
    // Nothing was downloaded with a token: the person has no Printables sign-in.
    assert!(fake
        .auth
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_empty());
}
