//! People (doc 22 phase 1): the role catalogue, Settings → People (list, add by invite
//! or temporary password, change role, disable, reset, sign out, delete), invite and
//! reset links, own password and name, and the audit log.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use foreman_core::{
    auth,
    error::AppError,
    permissions::{Permission, Role},
    repo::audit_event,
    users::{self, Invite, LinkKind, NewUser, UserPatch},
};
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{info, warn};

use super::auth::{err, internal, start_session};
use crate::{
    auth::{AuthCtx, AuthKind, ClientIp},
    state::AppState,
};

/// `AppError` → JSON error with the matching status.
fn app_err(e: AppError) -> Response {
    match e {
        AppError::NotFound(m) => err(StatusCode::NOT_FOUND, "not_found", m),
        AppError::InvalidInput(m) => err(StatusCode::BAD_REQUEST, "invalid", m),
        AppError::Forbidden(m) => err(StatusCode::FORBIDDEN, "forbidden", m),
        AppError::Conflict(m) => err(StatusCode::CONFLICT, "conflict", m),
        e => internal(e),
    }
}

/// One `audit_event` row for a change to people.
async fn audit(
    state: &AppState,
    ctx: &AuthCtx,
    ip: &ClientIp,
    action: &str,
    target: &str,
    summary: &str,
) {
    let ip = ip.0.to_string();
    let e = audit_event::NewEvent {
        user_id: ctx.user_id,
        username: Some(&ctx.username),
        via: ctx.via(),
        action,
        target: Some(target),
        summary,
        ip: Some(&ip),
    };
    if let Err(e) = audit_event::insert(&state.foreman_db.pool, e).await {
        warn!("audit write failed: {e}");
    }
}

/// Person-only actions (a key can't change people or passwords).
fn session_only(ctx: &AuthCtx) -> Option<Response> {
    super::auth::forbid_api_key(ctx)
}

// ---------------------------------------------------------------------------
// Catalogue
// ---------------------------------------------------------------------------

/// `GET /api/auth/roles` — every permission (id, group, label) and the preset roles.
pub async fn roles() -> Json<Value> {
    let permissions: Vec<Value> = Permission::ALL
        .iter()
        .map(|p| json!({ "id": p.id(), "group": p.group(), "label": p.label() }))
        .collect();
    let roles: Vec<Value> = Role::ALL
        .iter()
        .map(|r| {
            json!({
                "id": r,
                "label": r.label(),
                "rank": r.rank(),
                "permissions": r.permissions().ids(),
            })
        })
        .collect();
    Json(json!({ "permissions": permissions, "roles": roles }))
}

// ---------------------------------------------------------------------------
// People
// ---------------------------------------------------------------------------

/// `GET /api/users` — people, pending invites and which roles the caller may give.
pub async fn list(State(state): State<AppState>, Extension(ctx): Extension<AuthCtx>) -> Response {
    let pool = &state.foreman_db.pool;
    let people = match users::list(pool).await {
        Ok(u) => u,
        Err(e) => return app_err(e),
    };
    let invites = match users::list_invites(pool).await {
        Ok(i) => i,
        Err(e) => return app_err(e),
    };
    let assignable: Vec<Role> = Role::ALL
        .iter()
        .copied()
        .filter(|r| r.assignable_by(ctx.role))
        .collect();
    Json(json!({
        "users": people,
        "invites": invites,
        "assignable_roles": assignable,
        "me": ctx.user_id,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct CreateBody {
    username: String,
    #[serde(default)]
    display_name: String,
    password: String,
    role: Role,
    #[serde(default)]
    expires_at: Option<String>,
}

/// `POST /api/users` — add someone with a temporary password (the no-phone fallback to
/// an invite). They must pick their own password when they first sign in.
pub async fn create(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Json(b): Json<CreateBody>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let made = users::create(
        &state.foreman_db.pool,
        ctx.actor(),
        NewUser {
            username: &b.username,
            display_name: &b.display_name,
            password: &b.password,
            role: b.role,
            expires_at: b.expires_at.as_deref(),
            must_change_password: true,
        },
    )
    .await;
    match made {
        Ok(u) => {
            info!(username = %u.username, role = u.role.id(), "person added");
            audit(
                &state,
                &ctx,
                &ip,
                "user.create",
                &format!("user:{}", u.id),
                &format!("added {} as {}", u.username, u.role.label()),
            )
            .await;
            (StatusCode::CREATED, Json(u)).into_response()
        }
        Err(e) => app_err(e),
    }
}

#[derive(Deserialize)]
pub struct UpdateBody {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    role: Option<Role>,
    #[serde(default)]
    disabled: Option<bool>,
    /// Present-and-null clears the end date.
    #[serde(default, deserialize_with = "some_or_null")]
    expires_at: Option<Option<String>>,
}

/// Tells a missing field (`None`) from an explicit `null` (`Some(None)`).
fn some_or_null<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?))
}

/// `PATCH /api/users/{id}` — role, name, disabled, access end. A role change, disabling
/// or an ended access signs the person out everywhere.
pub async fn update(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Path(id): Path<i64>,
    Json(b): Json<UpdateBody>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let pool = &state.foreman_db.pool;
    let patch = UserPatch {
        display_name: b.display_name,
        role: b.role,
        disabled: b.disabled,
        expires_at: b.expires_at,
    };
    let up = match users::update(pool, ctx.actor(), id, patch).await {
        Ok(u) => u,
        Err(e) => return app_err(e),
    };
    if up.sign_out {
        if let Err(e) = auth::delete_user_sessions(pool, id, None).await {
            return internal(e);
        }
    }
    if !up.changes.is_empty() {
        audit(
            &state,
            &ctx,
            &ip,
            "user.update",
            &format!("user:{id}"),
            &format!("{}: {}", up.user.username, up.changes.join(", ")),
        )
        .await;
    }
    Json(up.user).into_response()
}

/// `DELETE /api/users/{id}` — their sessions, keys and links go too.
pub async fn delete(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Path(id): Path<i64>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    match users::delete(&state.foreman_db.pool, ctx.actor(), id).await {
        Ok(u) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.delete",
                &format!("user:{id}"),
                &format!("deleted {}", u.username),
            )
            .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => app_err(e),
    }
}

#[derive(Deserialize, Default)]
pub struct LinkBase {
    /// Where the app is reached (`https://print.example`); the link is built on it.
    #[serde(default)]
    base_url: Option<String>,
}

/// The page a link opens: the fragment never reaches a server log.
fn link_url(base: Option<&str>, headers: &HeaderMap, token: &str) -> String {
    let base = base
        .map(str::trim)
        .filter(|b| b.starts_with("http://") || b.starts_with("https://"))
        .map(|b| b.trim_end_matches('/').to_owned())
        .or_else(|| {
            headers
                .get(axum::http::header::HOST)
                .and_then(|h| h.to_str().ok())
                .map(|h| {
                    let scheme = if crate::auth::is_https(headers) {
                        "https"
                    } else {
                        "http"
                    };
                    format!("{scheme}://{h}")
                })
        })
        .unwrap_or_default();
    format!("{base}/join#{token}")
}

/// Black-on-white SVG QR code of `text` (phones scan the link).
fn qr_svg(text: &str) -> Option<String> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<svg::Color>()
            .min_dimensions(200, 200)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

fn link_body(url: String, expires_at: i64, extra: Value) -> Value {
    let mut v = json!({
        "url": url,
        "qr_svg": qr_svg(&url),
        "expires_at": expires_at,
    });
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    v
}

/// `POST /api/users/{id}/reset` — a one-time link to set a new password (48 h).
pub async fn reset(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Option<Json<LinkBase>>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let b = body.map(|Json(b)| b).unwrap_or_default();
    match users::create_reset(&state.foreman_db.pool, ctx.actor(), id).await {
        Ok((token, expires_at)) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.reset",
                &format!("user:{id}"),
                "password reset link made",
            )
            .await;
            let url = link_url(b.base_url.as_deref(), &headers, &token);
            Json(link_body(url, expires_at, json!({}))).into_response()
        }
        Err(e) => app_err(e),
    }
}

/// `POST /api/users/{id}/sign-out` — end every session of that person.
pub async fn sign_out(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Path(id): Path<i64>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let pool = &state.foreman_db.pool;
    let target = match users::get(pool, id).await {
        Ok(Some(u)) => u,
        Ok(None) => return err(StatusCode::NOT_FOUND, "not_found", format!("person {id}")),
        Err(e) => return app_err(e),
    };
    if target.role == Role::Owner && ctx.role != Role::Owner || target.role.rank() > ctx.role.rank()
    {
        return err(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!("you can't sign {} out", target.username),
        );
    }
    match auth::delete_user_sessions(pool, id, None).await {
        Ok(n) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.sign_out",
                &format!("user:{id}"),
                &format!("signed {} out of {n} sessions", target.username),
            )
            .await;
            Json(json!({ "signed_out": n })).into_response()
        }
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
pub struct InviteBody {
    display_name: String,
    role: Role,
    #[serde(default)]
    access_ends: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
}

/// `POST /api/users/invites` — a one-time link + QR (48 h). The person picks their
/// own username and password on it.
pub async fn invite(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    headers: HeaderMap,
    Json(b): Json<InviteBody>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let made = users::create_invite(
        &state.foreman_db.pool,
        ctx.actor(),
        &b.display_name,
        b.role,
        b.access_ends.as_deref(),
    )
    .await;
    match made {
        Ok((inv, token)) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.invite",
                &format!("invite:{}", inv.id),
                &format!("invited {} as {}", inv.display_name, inv.role.label()),
            )
            .await;
            let url = link_url(b.base_url.as_deref(), &headers, &token);
            let expires = inv.expires_at;
            (
                StatusCode::CREATED,
                Json(link_body(url, expires, json!({ "invite": inv }))),
            )
                .into_response()
        }
        Err(e) => app_err(e),
    }
}

/// `POST /api/users/invites/{id}/renew` — a new link for a pending invite (the old one
/// stops working).
pub async fn renew_invite(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Option<Json<LinkBase>>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let pool = &state.foreman_db.pool;
    match users::renew_invite(pool, ctx.actor(), id).await {
        Ok(token) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.invite_renew",
                &format!("invite:{id}"),
                "new invite link",
            )
            .await;
            let inv: Option<Invite> = users::list_invites(pool)
                .await
                .ok()
                .and_then(|l| l.into_iter().find(|i| i.id == id));
            let expires = inv.as_ref().map(|i| i.expires_at).unwrap_or_default();
            let url = link_url(b.base_url.as_deref(), &headers, &token);
            Json(link_body(url, expires, json!({ "invite": inv }))).into_response()
        }
        Err(e) => app_err(e),
    }
}

/// `DELETE /api/users/invites/{id}`
pub async fn cancel_invite(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Path(id): Path<i64>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    match users::cancel_invite(&state.foreman_db.pool, id).await {
        Ok(()) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.invite_cancel",
                &format!("invite:{id}"),
                "invite cancelled",
            )
            .await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => app_err(e),
    }
}

// ---------------------------------------------------------------------------
// Links (open: the person has no account or no password yet)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct TokenBody {
    token: String,
}

/// `POST /api/auth/link` (open) — what an invite/reset link is for. The token goes in
/// the body, never the URL.
pub async fn link_info(
    State(state): State<AppState>,
    ip: ClientIp,
    Json(b): Json<TokenBody>,
) -> Response {
    if let Some(r) = limited(&state, &ip) {
        return r;
    }
    match users::link_info(&state.foreman_db.pool, &b.token).await {
        Ok(info) => Json(info).into_response(),
        Err(e) => {
            fail(&state, &ip);
            app_err(e)
        }
    }
}

fn limited(state: &AppState, ip: &ClientIp) -> Option<Response> {
    let mut l = state.auth.limiter.lock().ok()?;
    l.check(ip.0, std::time::Instant::now()).err().map(|wait| {
        err(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("Too many tries. Wait {} s.", wait.as_secs().max(1)),
        )
    })
}

fn fail(state: &AppState, ip: &ClientIp) {
    if let Ok(mut l) = state.auth.limiter.lock() {
        l.fail(ip.0, std::time::Instant::now());
    }
}

#[derive(Deserialize)]
pub struct RedeemBody {
    token: String,
    #[serde(default)]
    username: Option<String>,
    password: String,
    #[serde(default)]
    remember: bool,
    #[serde(default)]
    return_token: bool,
}

/// `POST /api/auth/link/redeem` (open) — join from an invite, or set a new password from
/// a reset link; signs the person in.
pub async fn redeem(
    State(state): State<AppState>,
    ip: ClientIp,
    headers: HeaderMap,
    Json(b): Json<RedeemBody>,
) -> Response {
    if let Some(r) = limited(&state, &ip) {
        return r;
    }
    let pool = &state.foreman_db.pool;
    let (user, kind) =
        match users::redeem_link(pool, &b.token, b.username.as_deref(), &b.password).await {
            Ok(r) => r,
            Err(e) => {
                if matches!(e, AppError::NotFound(_)) {
                    fail(&state, &ip);
                }
                return app_err(e);
            }
        };
    let (action, summary) = match kind {
        LinkKind::Invite => (
            "user.join",
            format!("{} joined as {}", user.username, user.role.label()),
        ),
        LinkKind::Reset => (
            "user.password_reset",
            format!("{} set a new password", user.username),
        ),
    };
    let ips = ip.0.to_string();
    if let Err(e) = audit_event::insert(
        pool,
        audit_event::NewEvent {
            user_id: Some(user.id),
            username: Some(&user.username),
            via: "link",
            action,
            target: Some(&format!("user:{}", user.id)),
            summary: &summary,
            ip: Some(&ips),
        },
    )
    .await
    {
        warn!("audit write failed: {e}");
    }
    info!(username = %user.username, action, "invite/reset link used");
    start_session(&state, &ip, &headers, &user, b.remember, b.return_token).await
}

// ---------------------------------------------------------------------------
// Myself
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct PasswordBody {
    #[serde(default)]
    current: String,
    new: String,
}

/// `POST /api/auth/password` — change your own password (needs the current one). Other
/// sessions are signed out; this one stays.
pub async fn change_password(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
    Json(b): Json<PasswordBody>,
) -> Response {
    if let Some(r) = session_only(&ctx) {
        return r;
    }
    let Some(id) = ctx.user_id else {
        return err(StatusCode::CONFLICT, "setup_required", "finish setup first");
    };
    let pool = &state.foreman_db.pool;
    let ok = match users::password_hash(pool, id).await {
        Ok(Some(h)) => auth::verify_password(&b.current, &h),
        Ok(None) => false,
        Err(e) => return app_err(e),
    };
    if !ok {
        return err(
            StatusCode::BAD_REQUEST,
            "bad_credentials",
            "the current password is not right",
        );
    }
    if b.new == b.current {
        return err(
            StatusCode::BAD_REQUEST,
            "invalid",
            "pick a different password",
        );
    }
    if let Err(e) = users::set_password(pool, id, &b.new, false).await {
        return app_err(e);
    }
    let keep = match &ctx.kind {
        AuthKind::Session { token } => Some(token.as_str()),
        AuthKind::ApiKey { .. } => None,
    };
    if let Err(e) = auth::delete_user_sessions(pool, id, keep).await {
        return internal(e);
    }
    audit(
        &state,
        &ctx,
        &ip,
        "user.password",
        &format!("user:{id}"),
        "changed own password",
    )
    .await;
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
pub struct MeBody {
    display_name: String,
}

/// `PATCH /api/auth/me` — your display name.
pub async fn update_me(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(b): Json<MeBody>,
) -> Response {
    let Some(id) = ctx.user_id else {
        return err(StatusCode::CONFLICT, "setup_required", "finish setup first");
    };
    match users::set_display_name(&state.foreman_db.pool, id, &b.display_name).await {
        Ok(()) => Json(json!({ "display_name": b.display_name.trim() })).into_response(),
        Err(e) => app_err(e),
    }
}

/// `POST /api/auth/sign-out-everywhere` — end your other sessions (this one stays).
pub async fn sign_out_everywhere(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    ip: ClientIp,
) -> Response {
    let Some(id) = ctx.user_id else {
        return err(StatusCode::CONFLICT, "setup_required", "finish setup first");
    };
    let keep = match &ctx.kind {
        AuthKind::Session { token } => Some(token.as_str()),
        AuthKind::ApiKey { .. } => None,
    };
    match auth::delete_user_sessions(&state.foreman_db.pool, id, keep).await {
        Ok(n) => {
            audit(
                &state,
                &ctx,
                &ip,
                "user.sign_out",
                &format!("user:{id}"),
                &format!("signed out {n} other sessions"),
            )
            .await;
            Json(json!({ "signed_out": n })).into_response()
        }
        Err(e) => internal(e),
    }
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AuditQuery {
    user_id: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
}

/// `GET /api/audit?user_id=&before=&limit=` — newest first.
pub async fn audit_list(State(state): State<AppState>, Query(q): Query<AuditQuery>) -> Response {
    match audit_event::list(
        &state.foreman_db.pool,
        q.user_id,
        q.before,
        q.limit.unwrap_or(100),
    )
    .await
    {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => app_err(e),
    }
}
