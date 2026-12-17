//! Doc 22 enforcement: the route table covers every route (deny by default), each
//! preset role against routes, and the people API end to end.

use std::collections::BTreeSet;

use axum::{http::StatusCode, Router};
use foreman_core::{
    auth as core_auth,
    permissions::Role,
    repo::{audit_event, mcp_policy},
    users::{self, Actor, NewUser},
};
use serde_json::{json, Value};

use crate::{
    auth::needs_auth,
    auth_api_tests::{app, call, PW},
    route_perms::{Need, ROUTES},
    state::AppState,
};

// ---------------------------------------------------------------------------
// The table against the router
// ---------------------------------------------------------------------------

/// `(METHOD, route)` for every route `api_routes()` registers, read from its source.
fn registered_routes() -> BTreeSet<(String, String)> {
    // Windows checkouts have CRLF line ends.
    let src = include_str!("lib.rs").replace("\r\n", "\n");
    let start = src.find("fn api_routes()").expect("api_routes in lib.rs");
    let body = &src[start..];
    let body = &body[..body.find("\n}\n").expect("end of api_routes")];
    let mut out = BTreeSet::new();
    let mut rest = body;
    while let Some(i) = rest.find(".route(") {
        rest = &rest[i + ".route(".len()..];
        let mut depth = 1;
        let mut end = rest.len();
        for (k, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = k;
                        break;
                    }
                }
                _ => {}
            }
        }
        let expr = &rest[..end];
        let q1 = expr.find('"').expect("route path");
        let q2 = q1 + 1 + expr[q1 + 1..].find('"').expect("route path end");
        let path = &expr[q1 + 1..q2];
        let methods = &expr[q2 + 1..];
        for m in ["get", "post", "put", "patch", "delete"] {
            let pat = format!("{m}(");
            let mut off = 0;
            while let Some(p) = methods[off..].find(&pat) {
                let at = off + p;
                let prev = methods[..at].chars().last();
                if !prev.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':') {
                    out.insert((m.to_ascii_uppercase(), path.to_owned()));
                }
                off = at + pat.len();
            }
        }
        rest = &rest[end..];
    }
    out
}

fn guarded(path: &str) -> bool {
    path.starts_with("/api/") || path.starts_with("/ws/") || path.starts_with("/slicer/")
}

#[test]
fn every_route_declares_a_permission() {
    let routes = registered_routes();
    assert!(routes.len() > 200, "parser found only {}", routes.len());
    let table: BTreeSet<(String, String)> = ROUTES
        .iter()
        .map(|(m, p, _)| ((*m).to_owned(), (*p).to_owned()))
        .collect();
    let missing: Vec<_> = routes
        .iter()
        .filter(|(_, p)| guarded(p))
        .filter(|r| !table.contains(*r))
        .collect();
    assert!(
        missing.is_empty(),
        "routes with no permission in route_perms::ROUTES (add them): {missing:#?}"
    );
    let stale: Vec<_> = table.iter().filter(|r| !routes.contains(*r)).collect();
    assert!(
        stale.is_empty(),
        "route_perms entries with no route: {stale:#?}"
    );
    assert_eq!(table.len(), ROUTES.len(), "duplicate entries in ROUTES");
}

#[test]
fn open_routes_match_the_auth_layer() {
    for (m, p, need) in ROUTES {
        assert_eq!(
            *need == Need::Open,
            !needs_auth(p),
            "{m} {p}: the table and OPEN_ROUTES disagree"
        );
    }
}

// ---------------------------------------------------------------------------
// Roles against routes
// ---------------------------------------------------------------------------

pub(crate) async fn person(state: &AppState, username: &str, role: Role) -> (i64, String) {
    let pool = &state.foreman_db.pool;
    let owner = users::owner(pool).await.expect("q").expect("owner");
    let u = users::create(
        pool,
        Actor {
            id: Some(owner.id),
            role: Role::Owner,
        },
        NewUser {
            username,
            display_name: username,
            password: PW,
            role,
            expires_at: None,
            must_change_password: false,
        },
    )
    .await
    .expect("person");
    let (token, _) = core_auth::create_user_session(pool, Some(u.id), 3600, None, None)
        .await
        .expect("session");
    (u.id, token)
}

async fn owner_token(state: &AppState) -> String {
    let pool = &state.foreman_db.pool;
    let owner = users::owner(pool).await.expect("q").expect("owner");
    core_auth::create_user_session(pool, Some(owner.id), 3600, None, None)
        .await
        .expect("session")
        .0
}

async fn as_(
    app: &Router,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let auth = format!("Bearer {token}");
    let (s, _, b) = call(app, method, uri, &[("authorization", &auth)], body).await;
    (s, b)
}

fn concrete(route: &str) -> String {
    route
        .split('/')
        .map(|seg| {
            if seg == "{kind}" {
                "jog".to_owned()
            } else if seg.starts_with('{') {
                "1".to_owned()
            } else {
                seg.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Walk the whole table as Viewer and Operator: every route their role lacks the
/// permission for answers 403 "needs …" before the handler runs.
#[tokio::test]
async fn every_refused_route_says_what_it_needs() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    for role in [Role::Viewer, Role::Operator] {
        let (_, token) = person(&state, role.id(), role).await;
        let perms = role.permissions();
        let mut refused = 0;
        for (m, route, need) in ROUTES {
            let lacks = match need {
                Need::Perm(p) => !perms.has(*p),
                Need::Command => !perms.has(crate::route_perms::command_permission("jog")),
                Need::Open | Need::Signed => false,
            };
            if !lacks {
                continue;
            }
            let body = (*m != "GET" && *m != "DELETE").then(|| json!({}));
            let (s, b) = as_(&app, &token, m, &concrete(route), body).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{} {m} {route}: {b}", role.id());
            assert_eq!(b["code"], "permission", "{} {m} {route}: {b}", role.id());
            assert!(
                b["error"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("needs "),
                "{b}"
            );
            refused += 1;
        }
        assert!(refused > 20, "{} refused only {refused}", role.id());
    }
}

/// The matrix: each preset role × a sample of routes. `true` = allowed (anything but
/// a 403), `false` = 403.
#[tokio::test]
async fn preset_roles_matrix() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let owner = owner_token(&state).await;
    let (_, admin) = person(&state, "ada", Role::Admin).await;
    let (_, op) = person(&state, "otto", Role::Operator).await;
    let (_, viewer) = person(&state, "vera", Role::Viewer).await;
    let tokens = [
        ("owner", &owner),
        ("admin", &admin),
        ("operator", &op),
        ("viewer", &viewer),
    ];

    //  method, uri, body, [owner, admin, operator, viewer]
    let cases: &[(&str, &str, Option<Value>, [bool; 4])] = &[
        ("GET", "/api/printers", None, [true, true, true, true]),
        ("GET", "/api/auth/me", None, [true, true, true, true]),
        ("GET", "/api/queue", None, [true, true, true, true]),
        ("GET", "/api/users", None, [true, true, false, false]),
        ("GET", "/api/audit", None, [true, true, false, false]),
        (
            "POST",
            "/api/queue",
            Some(json!({})),
            [true, true, true, false],
        ),
        (
            "POST",
            "/api/printers/1/commands/cancel",
            Some(json!({})),
            [true, true, true, false],
        ),
        (
            "POST",
            "/api/printers/1/commands/emergency_stop",
            Some(json!({})),
            [true, true, true, false],
        ),
        (
            "POST",
            "/api/printers/1/commands/home",
            Some(json!({})),
            [true, true, true, false],
        ),
        (
            "POST",
            "/api/printers/1/commands/gcode",
            Some(json!({})),
            [true, true, false, false],
        ),
        (
            "POST",
            "/api/queue/1/move",
            Some(json!({})),
            [true, true, false, false],
        ),
        (
            "DELETE",
            "/api/library/entries/999",
            None,
            [true, true, false, false],
        ),
        (
            "POST",
            "/api/library/folders",
            Some(json!({})),
            [true, true, true, false],
        ),
        (
            "PUT",
            "/api/settings/network",
            Some(json!({ "allow_lan": false })),
            [true, true, false, false],
        ),
        (
            "POST",
            "/api/printers",
            Some(json!({})),
            [true, true, false, false],
        ),
        (
            "GET",
            "/ws/printers/1/terminal",
            None,
            [true, true, false, false],
        ),
        ("GET", "/api/auth/api-keys", None, [true, true, true, false]),
    ];
    for (method, uri, body, expect) in cases {
        for (i, (role, token)) in tokens.iter().enumerate() {
            let (s, b) = as_(&app, token, method, uri, body.clone()).await;
            let refused = s == StatusCode::FORBIDDEN && b["code"] == "permission";
            assert_eq!(!refused, expect[i], "{role} {method} {uri}: got {s} {b}");
        }
    }

    // `me` lists the role and its permissions for the frontend.
    let (_, b) = as_(&app, &viewer, "GET", "/api/auth/me", None).await;
    assert_eq!(b["role"], "viewer");
    assert_eq!(b["username"], "vera");
    let ids: Vec<&str> = b["permissions"]
        .as_array()
        .expect("perms")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(ids, Role::Viewer.permissions().ids());
    let (_, b) = as_(&app, &owner, "GET", "/api/auth/me", None).await;
    assert_eq!(b["role"], "owner");
}

// ---------------------------------------------------------------------------
// People API
// ---------------------------------------------------------------------------

#[tokio::test]
async fn invite_redeem_and_sign_in() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let owner = owner_token(&state).await;
    let (s, b) = as_(
        &app,
        &owner,
        "POST",
        "/api/users/invites",
        Some(json!({ "display_name": "Anna", "role": "operator", "base_url": "http://10.0.0.10:9090" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let url = b["url"].as_str().expect("url");
    assert!(url.starts_with("http://10.0.0.10:9090/join#fmi_"), "{url}");
    assert!(b["qr_svg"].as_str().expect("qr").contains("<svg"));
    let token = url.split('#').nth(1).expect("token").to_owned();

    // The link page (no sign-in).
    let (s, _, info) = call(
        &app,
        "POST",
        "/api/auth/link",
        &[],
        Some(json!({ "token": token })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{info}");
    assert_eq!(info["kind"], "invite");
    assert_eq!(info["role"], "operator");
    assert_eq!(info["invited_by"], "admin");
    let (_, list) = as_(&app, &owner, "GET", "/api/users", None).await;
    assert_eq!(list["invites"].as_array().expect("invites").len(), 1);

    let (s, _, joined) = call(
        &app,
        "POST",
        "/api/auth/link/redeem",
        &[],
        Some(json!({ "token": token, "username": "anna", "password": PW, "return_token": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{joined}");
    let anna = joined["token"].as_str().expect("session").to_owned();
    let (_, me) = as_(&app, &anna, "GET", "/api/auth/me", None).await;
    assert_eq!(me["role"], "operator");
    assert_eq!(me["display_name"], "Anna");
    // Single use.
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/link/redeem",
        &[],
        Some(json!({ "token": token, "username": "anna2", "password": PW })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    // Signs in with the password they picked.
    let (s, _, _) = call(
        &app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "ANNA", "password": PW })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    // The join and the invite are in the audit log.
    let rows = audit_event::list(&state.foreman_db.pool, None, None, 50)
        .await
        .expect("audit");
    assert!(rows.iter().any(|r| r.action == "user.invite"));
    assert!(rows
        .iter()
        .any(|r| r.action == "user.join" && r.username.as_deref() == Some("anna")));
}

#[tokio::test]
async fn role_change_disable_and_reset_end_sessions() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let owner = owner_token(&state).await;
    let (id, tok) = person(&state, "otto", Role::Operator).await;

    // Role change: old session gone.
    let (s, b) = as_(
        &app,
        &owner,
        "PATCH",
        &format!("/api/users/{id}"),
        Some(json!({ "role": "viewer" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Disabled: can't sign in, new sessions refused.
    let tok = core_auth::create_user_session(&state.foreman_db.pool, Some(id), 3600, None, None)
        .await
        .expect("s")
        .0;
    let (s, b) = as_(
        &app,
        &owner,
        "PATCH",
        &format!("/api/users/{id}"),
        Some(json!({ "disabled": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, b) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "{b}");
    let (s, _, b) = call(
        &app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "otto", "password": PW })),
    )
    .await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("account_disabled"))
    );
    let (s, _) = as_(
        &app,
        &owner,
        "PATCH",
        &format!("/api/users/{id}"),
        Some(json!({ "disabled": false })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // Reset link: new password works, the person's sessions end.
    let tok = core_auth::create_user_session(&state.foreman_db.pool, Some(id), 3600, None, None)
        .await
        .expect("s")
        .0;
    let (s, b) = as_(
        &app,
        &owner,
        "POST",
        &format!("/api/users/{id}/reset"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let link = b["url"]
        .as_str()
        .expect("url")
        .split('#')
        .nth(1)
        .expect("t")
        .to_owned();
    let (s, _, b) = call(
        &app,
        "POST",
        "/api/auth/link/redeem",
        &[],
        Some(json!({ "token": link, "password": "otto's new password" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Sign out everywhere (admin action).
    let tok = core_auth::create_user_session(&state.foreman_db.pool, Some(id), 3600, None, None)
        .await
        .expect("s")
        .0;
    let (s, b) = as_(
        &app,
        &owner,
        "POST",
        &format!("/api/users/{id}/sign-out"),
        None,
    )
    .await;
    // This one and the one the reset link signed in with.
    assert_eq!((s, b["signed_out"].as_u64()), (StatusCode::OK, Some(2)));
    let (s, _) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let rows = audit_event::list(&state.foreman_db.pool, None, None, 100)
        .await
        .expect("audit");
    assert!(rows
        .iter()
        .any(|r| r.action == "user.update" && r.summary.contains("role operator → viewer")));
    assert!(rows.iter().any(|r| r.action == "PATCH /api/users/{id}"
        && r.target.as_deref() == Some(format!("/api/users/{id}").as_str())));
}

#[tokio::test]
async fn guards_owner_untouchable_and_levels() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let owner_id = users::owner(&state.foreman_db.pool)
        .await
        .expect("q")
        .expect("o")
        .id;
    let (_, admin) = person(&state, "ada", Role::Admin).await;
    // An admin can't disable or delete the owner, or make another owner.
    let (s, b) = as_(
        &app,
        &admin,
        "PATCH",
        &format!("/api/users/{owner_id}"),
        Some(json!({ "disabled": true })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{b}");
    let (s, _) = as_(
        &app,
        &admin,
        "DELETE",
        &format!("/api/users/{owner_id}"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = as_(
        &app,
        &admin,
        "POST",
        "/api/users/invites",
        Some(json!({ "display_name": "X", "role": "owner" })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // An admin can't delete themself.
    let (_, me) = as_(&app, &admin, "GET", "/api/auth/me", None).await;
    let my_id = me["user_id"].as_i64().expect("id");
    let (s, _) = as_(&app, &admin, "DELETE", &format!("/api/users/{my_id}"), None).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[tokio::test]
async fn temporary_password_must_be_changed_first() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let owner = owner_token(&state).await;
    let (s, b) = as_(
        &app,
        &owner,
        "POST",
        "/api/users",
        Some(json!({ "username": "tess", "display_name": "Tess", "password": "temporary pw 1", "role": "viewer" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    assert_eq!(b["must_change_password"], true);
    let (s, _, b) = call(
        &app,
        "POST",
        "/api/auth/login",
        &[],
        Some(json!({ "username": "tess", "password": "temporary pw 1", "return_token": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["must_change_password"], true);
    let tok = b["token"].as_str().expect("t").to_owned();
    let (s, b) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(
        (s, b["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("password_change_required"))
    );
    let (s, _) = as_(&app, &tok, "GET", "/api/auth/me", None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, b) = as_(
        &app,
        &tok,
        "POST",
        "/api/auth/password",
        Some(json!({ "current": "temporary pw 1", "new": "my own password" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _) = as_(&app, &tok, "GET", "/api/printers", None).await;
    assert_eq!(s, StatusCode::OK, "this session stays and is free now");
}

#[tokio::test]
async fn api_keys_act_as_their_person() {
    let dir = tempfile::TempDir::new().expect("dir");
    let (app, state) = app(&dir, true).await;
    let (_, viewer) = person(&state, "vera", Role::Viewer).await;
    // Viewers have no self.api_keys.
    let (s, _) = as_(
        &app,
        &viewer,
        "POST",
        "/api/auth/api-keys",
        Some(json!({ "name": "x" })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (_, op) = person(&state, "otto", Role::Operator).await;
    let (s, b) = as_(
        &app,
        &op,
        "POST",
        "/api/auth/api-keys",
        Some(json!({ "name": "otto's script" })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let key = b["secret"].as_str().expect("secret").to_owned();
    let key_id = b["key"]["id"].as_i64().expect("id");
    // The key can do what Otto can, not more.
    let (s, _, _) = call(&app, "GET", "/api/printers", &[("x-api-key", &key)], None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, b) = call(&app, "GET", "/api/users", &[("x-api-key", &key)], None).await;
    assert_eq!(
        (s, b["error"].as_str()),
        (StatusCode::FORBIDDEN, Some("needs users.manage"))
    );
    // Otto sees only his own key; the owner sees all.
    let owner = owner_token(&state).await;
    core_auth::create_api_key(&state.foreman_db.pool, "owner's")
        .await
        .expect("k");
    let (_, mine) = as_(&app, &op, "GET", "/api/auth/api-keys", None).await;
    assert_eq!(mine.as_array().expect("keys").len(), 1);
    let (_, all) = as_(&app, &owner, "GET", "/api/auth/api-keys", None).await;
    assert_eq!(all.as_array().expect("keys").len(), 2);

    // MCP calls through the key are held to Otto's permissions too.
    mcp_policy::set(
        &state.foreman_db.pool,
        key_id,
        &mcp_policy::McpPolicy {
            tools: Some(vec!["send_gcode".into()]),
            allow_destructive: true,
            rate_per_minute: 60,
        },
    )
    .await
    .expect("policy");
    let (s, _, b) = call(
        &app,
        "POST",
        "/mcp",
        &[("authorization", &format!("Bearer {key}")), ("mcp-protocol-version", "2025-11-25")],
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "send_gcode", "arguments": { "printer_id": 1, "command": "M115" } } })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let text = b["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("needs printer.console"), "{b}");
    // Deleting Otto ends the key.
    let otto_id = users::list(&state.foreman_db.pool)
        .await
        .expect("q")
        .into_iter()
        .find(|u| u.username == "otto")
        .expect("otto")
        .id;
    let (s, _) = as_(
        &app,
        &owner,
        "DELETE",
        &format!("/api/users/{otto_id}"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = call(&app, "GET", "/api/printers", &[("x-api-key", &key)], None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn migration_moves_the_admin_to_owner() {
    // A database from before doc 22: one admin, a session, a key.
    let dir = tempfile::TempDir::new().expect("dir");
    let (_, state) = app(&dir, true).await;
    let pool = &state.foreman_db.pool;
    let owner = users::owner(pool).await.expect("q").expect("owner");
    assert_eq!((owner.id, owner.username.as_str()), (1, "admin"));
    assert_eq!(owner.role, Role::Owner);
    assert!(core_auth::check_login(pool, "admin", PW).await.expect("q"));
}
