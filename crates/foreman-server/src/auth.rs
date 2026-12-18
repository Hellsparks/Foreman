//! Request authentication for `/api/*` and `/ws/*`.
//!
//! Credentials, checked in order: `X-Api-Key` header (API key), `Authorization: Bearer`
//! (session token, Tauri/other clients), the `foreman_session` HttpOnly cookie (browser),
//! and on snapshot/download/WebSocket routes a scoped `?token=` from
//! `POST /api/auth/url-token` (session tokens are never accepted in URLs).

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::extract::MatchedPath;
use axum::{
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use foreman_core::{
    auth,
    error::AppError,
    permissions::{PermSet, Permission, Role},
    repo::audit_event,
    users::{self, User},
};
use serde_json::json;
use tracing::warn;

use crate::{route_perms, state::AppState};

pub const SESSION_COOKIE: &str = "foreman_session";
pub const SESSION_TTL_SECS: i64 = 12 * 3600;
pub const REMEMBER_TTL_SECS: i64 = 30 * 24 * 3600;
pub const SETUP_CODE_TTL: Duration = Duration::from_secs(24 * 3600);
pub const MAX_FAILED_TRIES: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(60);

/// Routes reachable without credentials.
const OPEN_ROUTES: &[&str] = &[
    "/api/health",
    "/api/info",
    "/api/auth/setup",
    "/api/auth/login",
    "/api/auth/link",
    "/api/auth/link/redeem",
];

/// The only API routes an unclaimed server (no admin yet) answers.
const UNCLAIMED_ROUTES: &[&str] = &["/api/health", "/api/info", "/api/auth/setup"];

/// Lifetime of a scoped URL token (`POST /api/auth/url-token`).
pub const URL_TOKEN_TTL: Duration = Duration::from_secs(60);
const URL_TOKEN_PREFIX: &str = "fmu_";

// ---------------------------------------------------------------------------
// Setup code
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum SetupCodeError {
    Used,
    Expired,
    Wrong,
}

/// One-time code printed at startup when no admin exists.
pub struct SetupCode {
    code: String,
    created: Instant,
    used: bool,
}

impl SetupCode {
    pub fn new(code: String, created: Instant) -> Self {
        Self {
            code,
            created,
            used: false,
        }
    }

    /// Validate without consuming (consume with [`mark_used`](Self::mark_used) once setup succeeds).
    pub fn check(&self, input: &str, now: Instant) -> Result<(), SetupCodeError> {
        if self.used {
            return Err(SetupCodeError::Used);
        }
        if now.saturating_duration_since(self.created) > SETUP_CODE_TTL {
            return Err(SetupCodeError::Expired);
        }
        let normalized: String = input
            .trim()
            .to_ascii_uppercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if auth::secure_eq(&normalized, &self.code) {
            Ok(())
        } else {
            Err(SetupCodeError::Wrong)
        }
    }

    pub fn mark_used(&mut self) {
        self.used = true;
    }

    /// The code while it can still be redeemed (desktop Mode A prefills it).
    pub fn current(&self, now: Instant) -> Option<&str> {
        (!self.used && now.saturating_duration_since(self.created) <= SETUP_CODE_TTL)
            .then_some(self.code.as_str())
    }
}

// ---------------------------------------------------------------------------
// Rate limiter: MAX_FAILED_TRIES failures per IP, then a LOCKOUT pause
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Attempts {
    fails: u32,
    locked_until: Option<Instant>,
}

#[derive(Default)]
pub struct RateLimiter {
    by_ip: HashMap<IpAddr, Attempts>,
}

impl RateLimiter {
    /// `Err(retry_after)` while the IP is paused.
    pub fn check(&mut self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        if let Some(a) = self.by_ip.get_mut(&ip) {
            if let Some(until) = a.locked_until {
                if now < until {
                    return Err(until - now);
                }
                a.locked_until = None;
                a.fails = 0;
            }
        }
        Ok(())
    }

    /// Record a failure; returns tries left before the pause (0 = now paused).
    pub fn fail(&mut self, ip: IpAddr, now: Instant) -> u32 {
        let a = self.by_ip.entry(ip).or_default();
        a.fails += 1;
        if a.fails >= MAX_FAILED_TRIES {
            a.fails = 0;
            a.locked_until = Some(now + LOCKOUT);
            return 0;
        }
        MAX_FAILED_TRIES - a.fails
    }

    /// [`check`](Self::check) and [`fail`](Self::fail) in one step: the try is counted
    /// before the password is looked at, so parallel requests can't all pass the check.
    /// Call [`success`](Self::success) when it turns out right.
    pub fn take(&mut self, ip: IpAddr, now: Instant) -> Result<u32, Duration> {
        self.check(ip, now)?;
        Ok(self.fail(ip, now))
    }

    pub fn success(&mut self, ip: IpAddr) {
        self.by_ip.remove(&ip);
    }
}

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct AuthState {
    pub setup_code: Mutex<Option<SetupCode>>,
    pub limiter: Mutex<RateLimiter>,
    pub url_grants: Mutex<UrlGrants>,
    pub deny_log: Mutex<DenyLog>,
}

// ---------------------------------------------------------------------------
// Denied-request log (401/403)
// ---------------------------------------------------------------------------

/// Why a request was refused; handlers attach it to 401/403 responses as an extension.
#[derive(Clone, Debug)]
pub struct DenyReason(pub String);

/// One log line per (IP, reason) per [`DENY_LOG_WINDOW`]; repeats are counted and
/// reported on the next line.
#[derive(Default)]
pub struct DenyLog {
    seen: HashMap<(IpAddr, String), (Instant, u32)>,
}

pub const DENY_LOG_WINDOW: Duration = Duration::from_secs(60);
const DENY_LOG_MAX_KEYS: usize = 4096;

impl DenyLog {
    /// `Some(suppressed_since_last_line)` when this denial should be logged now.
    pub fn should_log(&mut self, ip: IpAddr, reason: &str, now: Instant) -> Option<u32> {
        if self.seen.len() >= DENY_LOG_MAX_KEYS {
            self.seen
                .retain(|_, (t, _)| now.duration_since(*t) < DENY_LOG_WINDOW);
        }
        match self.seen.get_mut(&(ip, reason.to_owned())) {
            Some((t, n)) if now.duration_since(*t) < DENY_LOG_WINDOW => {
                *n += 1;
                None
            }
            Some((t, n)) => {
                let suppressed = *n;
                *t = now;
                *n = 0;
                Some(suppressed)
            }
            None => {
                self.seen.insert((ip, reason.to_owned()), (now, 0));
                Some(0)
            }
        }
    }
}

/// Warn about a refused request: IP, method, route (no query, so no URL token) and reason.
fn log_denied(state: &AppState, ip: IpAddr, method: &str, path: &str, status: u16, reason: &str) {
    let Ok(mut log) = state.auth.deny_log.lock() else {
        return;
    };
    if let Some(suppressed) = log.should_log(ip, reason, Instant::now()) {
        if suppressed > 0 {
            warn!(%ip, method, route = path, status, reason, suppressed, "auth denied (repeats since last line)");
        } else {
            warn!(%ip, method, route = path, status, reason, "auth denied");
        }
    }
}

// ---------------------------------------------------------------------------
// Scoped URL tokens (for <img src>, <a href>, WebSockets)
// ---------------------------------------------------------------------------

struct UrlGrant {
    path: String,
    ctx: AuthCtx,
    expires: Instant,
}

/// Short-lived tokens bound to one path; stored hashed, in memory only.
#[derive(Default)]
pub struct UrlGrants {
    by_hash: HashMap<String, UrlGrant>,
}

/// Paths a URL token can be issued for: camera snapshots, file downloads, WebSockets.
pub fn url_token_path_allowed(path: &str) -> bool {
    let printer_tail = |prefix: &str, tail: &str| {
        path.strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(tail))
            .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
    };
    path == "/ws/events"
        // Models: site pictures through Foreman's proxy (site CDNs only, read-only).
        || path == "/api/models-web/img"
        || printer_tail("/api/printers/", "/snapshot")
        || printer_tail("/api/printers/", "/files/download")
        || printer_tail("/ws/printers/", "/terminal")
        || printer_tail("/api/library/files/", "/thumb")
        || printer_tail("/api/library/files/", "/download")
        || printer_tail("/api/printers/", "/storage/thumb")
        || printer_tail("/api/printers/", "/storage/download")
        || printer_tail("/api/shaketune/runs/", "/png")
        || printer_tail("/api/shaketune/runs/", "/raw")
}

impl UrlGrants {
    pub fn issue(&mut self, path: &str, ctx: AuthCtx, now: Instant) -> Result<String, AppError> {
        self.by_hash.retain(|_, g| g.expires > now);
        let token = auth::random_token(URL_TOKEN_PREFIX)?;
        self.by_hash.insert(
            auth::token_hash(&token),
            UrlGrant {
                path: path.to_owned(),
                ctx,
                expires: now + URL_TOKEN_TTL,
            },
        );
        Ok(token)
    }

    /// The grant's identity if `token` is valid for exactly `path` at `now`.
    pub fn check(&self, token: &str, path: &str, now: Instant) -> Option<AuthCtx> {
        let g = self.by_hash.get(&auth::token_hash(token))?;
        (g.path == path && now < g.expires).then(|| g.ctx.clone())
    }
}

/// `token=…` query values replaced, so URLs can be logged safely.
pub fn redact_token(uri: &str) -> String {
    let Some((base, query)) = uri.split_once('?') else {
        return uri.to_owned();
    };
    let query: Vec<String> = query
        .split('&')
        .map(|kv| match kv.split_once('=') {
            Some(("token", _)) => "token=REDACTED".to_owned(),
            _ => kv.to_owned(),
        })
        .collect();
    format!("{base}?{}", query.join("&"))
}

/// Facts about this server (for `/api/info`, the network setting and mDNS).
pub struct ServerInfo {
    pub server_id: String,
    pub version: &'static str,
    pub desktop_mode: bool,
    pub configured_host: String,
    pub port: u16,
    pub hostname: String,
    pub magic_dns: Option<String>,
    /// Host the listener is bound to; sending a new value rebinds it.
    pub bind: tokio::sync::watch::Sender<String>,
}

impl ServerInfo {
    pub fn bound_host(&self) -> String {
        self.bind.borrow().clone()
    }
}

/// Who made the request (inserted by [`require_auth`]).
#[derive(Clone, Debug)]
pub struct AuthCtx {
    pub username: String,
    pub kind: AuthKind,
    /// The person; `None` for the desktop app's in-process session before setup.
    pub user_id: Option<i64>,
    pub role: Role,
    /// What this request may do: the role's permissions.
    pub perms: PermSet,
    /// Must set a new password before doing anything else.
    pub must_change_password: bool,
}

#[derive(Clone, Debug)]
pub enum AuthKind {
    Session {
        token: String,
    },
    ApiKey {
        id: i64,
        /// A printer's slicer key: refused outside the slicer upload routes.
        printer_id: Option<i64>,
    },
}

impl AuthCtx {
    /// A person's request.
    pub fn for_user(u: &User, kind: AuthKind) -> Self {
        AuthCtx {
            username: u.username.clone(),
            kind,
            user_id: Some(u.id),
            role: u.role,
            perms: u.role.permissions(),
            must_change_password: u.must_change_password,
        }
    }

    /// The desktop app before setup (Mode A): owner rights, no person yet.
    pub fn local_owner(kind: AuthKind) -> Self {
        AuthCtx {
            username: LOCAL_APP_USER.to_owned(),
            kind,
            user_id: None,
            role: Role::Owner,
            perms: Role::Owner.permissions(),
            must_change_password: false,
        }
    }

    pub fn can(&self, p: Permission) -> bool {
        self.perms.has(p)
    }

    /// For the people rules in foreman-core.
    pub fn actor(&self) -> users::Actor {
        users::Actor {
            id: self.user_id,
            role: self.role,
        }
    }

    /// `session`, `api_key` (audit `via`).
    pub fn via(&self) -> &'static str {
        match self.kind {
            AuthKind::Session { .. } => "session",
            AuthKind::ApiKey { .. } => "api_key",
        }
    }

    /// The printer a slicer key belongs to.
    pub fn slicer_printer(&self) -> Option<i64> {
        match self.kind {
            AuthKind::ApiKey { printer_id, .. } => printer_id,
            AuthKind::Session { .. } => None,
        }
    }
}

/// The OctoPrint routes a slicer calls: at the server root, and one set per printer.
fn is_slicer_route(path: &str) -> bool {
    path.starts_with("/slicer/")
        || matches!(path, "/api/version" | "/api/server" | "/api/files/local")
}

/// Peer IP from the connection (falls back to loopback when unavailable, e.g. in tests).
pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(ClientIp(peer_ip(&parts.extensions)))
    }
}

/// Peer IP with IPv4-mapped IPv6 (`::ffff:a.b.c.d` from the dual-stack listener) unwrapped.
fn peer_ip(ext: &axum::http::Extensions) -> IpAddr {
    ext.get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_canonical())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

// ---------------------------------------------------------------------------
// Bind rule
// ---------------------------------------------------------------------------

pub fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

/// Address to listen on.
///
/// - Server: the configured address, even before setup (an unclaimed server only
///   answers health, info and setup until the admin exists).
/// - Desktop Mode A: loopback unless an admin exists and "Let other devices connect" is on.
pub fn effective_bind_host(
    configured: &str,
    has_admin: bool,
    desktop_mode: bool,
    allow_lan: bool,
) -> String {
    if desktop_mode {
        if !(has_admin && allow_lan) {
            return "127.0.0.1".into();
        }
        if is_loopback(configured) {
            return "0.0.0.0".into();
        }
    }
    configured.to_owned()
}

// ---------------------------------------------------------------------------
// Cookies
// ---------------------------------------------------------------------------

/// Whether the browser reached us over HTTPS. Foreman itself serves plain HTTP, so this
/// is what a TLS proxy (Tailscale Serve, nginx, Caddy) or the browser's `Origin` says.
/// A forged header only changes the flag on the forger's own cookie.
pub fn is_https(headers: &HeaderMap) -> bool {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let first = |v: &str| v.split(',').next().unwrap_or_default().trim().to_owned();
    value("x-forwarded-proto").is_some_and(|v| first(v).eq_ignore_ascii_case("https"))
        || value("forwarded").is_some_and(|v| {
            first(v)
                .split(';')
                .any(|p| p.trim().eq_ignore_ascii_case("proto=https"))
        })
        || value("origin").is_some_and(|v| v.starts_with("https://"))
}

pub fn session_cookie(token: &str, remember: bool, secure: bool) -> String {
    let max_age = if remember {
        format!("; Max-Age={REMEMBER_TTL_SECS}")
    } else {
        String::new()
    };
    let secure = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/{max_age}{secure}")
}

pub fn clear_session_cookie(secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{secure}")
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == SESSION_COOKIE && !v.is_empty()).then(|| v.to_owned())
        })
}

/// The session token from `Authorization: Bearer` or the session cookie.
pub fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| t.trim().to_owned())
        .or_else(|| cookie_token(headers))
}

fn query_token(req: &Request) -> Option<String> {
    req.uri().query()?.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == "token" && !v.is_empty()).then(|| v.to_owned())
    })
}

// ---------------------------------------------------------------------------
// Middleware
// ---------------------------------------------------------------------------

fn unauthorized(code: &'static str, message: &str, reason: &str) -> Response {
    let mut r = (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": message, "code": code })),
    )
        .into_response();
    r.extensions_mut().insert(DenyReason(reason.to_owned()));
    r
}

fn not_set_up() -> Response {
    let mut r = (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": "server not set up", "code": "setup_required" })),
    )
        .into_response();
    r.extensions_mut()
        .insert(DenyReason("server not set up".into()));
    r
}

/// The API surface: everything else is the static frontend. `/slicer/{id}/api/…`
/// is the per-printer slicer upload.
fn is_api_path(path: &str) -> bool {
    path.starts_with("/api/") || path.starts_with("/ws/") || path.starts_with("/slicer/")
}

pub fn needs_auth(path: &str) -> bool {
    is_api_path(path) && !OPEN_ROUTES.contains(&path)
}

/// Audit name for sessions minted in-process by the desktop app before an admin exists.
pub const LOCAL_APP_USER: &str = "local";

/// Credentials on the request: API key, bearer/cookie session, or a scoped URL token.
/// Session tokens are never taken from the URL. `Ok` carries the person the session or
/// key belongs to (`None`: made in-process or before doc 22, acts as the owner); `Err`
/// carries the reason for the log.
async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(AuthKind, Option<i64>), &'static str> {
    let pool = &state.foreman_db.pool;
    if let Some(key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        return match auth::check_api_key(pool, key.trim()).await {
            Ok(Some(k)) => Ok((
                AuthKind::ApiKey {
                    id: k.id,
                    printer_id: k.printer_id,
                },
                k.user_id,
            )),
            _ => Err("invalid API key"),
        };
    }
    let t = session_token(headers).ok_or("no credentials")?;
    match auth::session_user(pool, &t, chrono::Utc::now().timestamp()).await {
        Ok(Some(user)) => Ok((AuthKind::Session { token: t }, user)),
        _ => Err("invalid or expired session"),
    }
}

/// The person behind a session or key (no person = the owner). `Err` when the account
/// is gone, disabled or its access ended.
pub async fn resolve_user(
    pool: &sqlx::SqlitePool,
    user_id: Option<i64>,
) -> Result<User, &'static str> {
    let found = match user_id {
        Some(id) => users::get(pool, id).await,
        None => users::owner(pool).await,
    };
    let u = match found {
        Ok(Some(u)) => u,
        Ok(None) => return Err("account no longer exists"),
        Err(e) => {
            warn!("auth: user lookup failed: {e}");
            return Err("user lookup failed");
        }
    };
    let now = chrono::Utc::now();
    if !u.is_active(now) {
        return Err("account disabled");
    }
    if let Err(e) = users::touch(pool, u.id, now).await {
        warn!("auth: last-seen update failed: {e}");
    }
    Ok(u)
}

fn forbidden(code: &'static str, message: String, reason: String) -> Response {
    let mut r = (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": message, "code": code })),
    )
        .into_response();
    r.extensions_mut().insert(DenyReason(reason));
    r
}

/// The route-table check (doc 22): `Some(403)` when `ctx` may not call this route.
/// Routes missing from [`route_perms::ROUTES`] are refused (deny by default).
pub fn check_route(
    ctx: &AuthCtx,
    method: &axum::http::Method,
    route: &str,
    path: &str,
) -> Option<Response> {
    let needed = match route_perms::required(method, route, path) {
        Ok(p) => p,
        Err(()) => {
            warn!(%method, route, "route has no permission in route_perms: refused");
            return Some(forbidden(
                "no_permission_declared",
                "this route has no permission declared; refused".into(),
                format!("{method} {route} missing from the route table"),
            ));
        }
    };
    if ctx.must_change_password
        && !matches!(
            route_perms::need(method, route),
            Some(route_perms::Need::Open | route_perms::Need::Signed)
        )
    {
        return Some(forbidden(
            "password_change_required",
            "set a new password first".into(),
            "password change required".into(),
        ));
    }
    match needed {
        Some(p) if !ctx.can(p) => Some(forbidden(
            "permission",
            format!("needs {}", p.id()),
            format!("needs {}", p.id()),
        )),
        _ => None,
    }
}

/// Mutating requests leave a row in `audit_event`.
fn is_mutating(method: &axum::http::Method) -> bool {
    !matches!(
        *method,
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    )
}

/// Write the audit row for one request (doc 22: one per mutating request).
pub async fn audit_request(
    state: &AppState,
    ctx: &AuthCtx,
    via: &str,
    action: &str,
    path: &str,
    status: StatusCode,
    ip: Option<IpAddr>,
) {
    let ip = ip.map(|i| i.to_string());
    let e = audit_event::NewEvent {
        user_id: ctx.user_id,
        username: Some(&ctx.username),
        via,
        action,
        target: Some(path),
        summary: status.as_str(),
        ip: ip.as_deref(),
    };
    if let Err(e) = audit_event::insert(&state.foreman_db.pool, e).await {
        warn!("audit write failed: {e}");
    }
}

/// Layer for the MCP's in-process router: the same route-table check and audit row,
/// as the calling key's person (there is no [`require_auth`] on that router).
pub async fn check_in_process(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let Some(ctx) = req.extensions().get::<AuthCtx>().cloned() else {
        return forbidden(
            "unauthorized",
            "no caller".into(),
            "in-process call without a caller".into(),
        );
    };
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned());
    if let Some(route) = &route {
        if let Some(r) = check_route(&ctx, &method, route, &path) {
            return r;
        }
    }
    let resp = next.run(req).await;
    if let Some(route) = route.filter(|_| is_mutating(&method)) {
        audit_request(
            &state,
            &ctx,
            "mcp",
            &format!("{method} {route}"),
            &path,
            resp.status(),
            None,
        )
        .await;
    }
    resp
}

fn url_grant(state: &AppState, req: &Request, path: &str) -> Option<AuthCtx> {
    if req.method() != axum::http::Method::GET || !url_token_path_allowed(path) {
        return None;
    }
    let token = query_token(req)?;
    let grants = state.auth.url_grants.lock().ok()?;
    grants.check(&token, path, Instant::now())
}

/// Reject unauthenticated requests to protected routes; attach [`AuthCtx`] otherwise.
/// Every 401/403 (from here or a handler) is logged via [`log_denied`].
///
/// An unclaimed server (no admin) answers only health, info and setup; everything else
/// is 403 — except in-process desktop sessions (Mode A, loopback-only until setup).
pub async fn require_auth(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    if !is_api_path(&path) {
        return next.run(req).await;
    }
    let ip = peer_ip(req.extensions());
    let method = req.method().to_string();
    let resp = gate(&state, req, next, &path).await;
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        let reason = resp
            .extensions()
            .get::<DenyReason>()
            .map(|r| r.0.as_str())
            .unwrap_or("refused by handler");
        log_denied(&state, ip, &method, &path, status.as_u16(), reason);
    }
    resp
}

async fn gate(state: &AppState, mut req: Request, next: Next, path: &str) -> Response {
    let pool = &state.foreman_db.pool;
    let has_owner = match auth::has_admin(pool).await {
        Ok(a) => a,
        Err(e) => {
            warn!("auth: owner lookup failed: {e}");
            return unauthorized("unauthorized", "sign in required", "owner lookup failed");
        }
    };

    if !has_owner {
        if UNCLAIMED_ROUTES.contains(&path) {
            return next.run(req).await;
        }
        return match authenticate(state, req.headers()).await {
            Ok((kind @ AuthKind::Session { .. }, _)) => {
                req.extensions_mut().insert(AuthCtx::local_owner(kind));
                next.run(req).await
            }
            _ => not_set_up(),
        };
    }

    if !needs_auth(path) {
        return next.run(req).await;
    }
    let ctx = match authenticate(state, req.headers()).await {
        Ok((kind, user_id)) => match resolve_user(pool, user_id).await {
            Ok(u) => Ok(AuthCtx::for_user(&u, kind)),
            Err(reason) => Err(reason),
        },
        Err(reason) => match url_grant(state, &req, path) {
            Some(ctx) => Ok(ctx),
            None if query_token(&req).is_some() => Err("invalid or expired URL token"),
            None => Err(reason),
        },
    };
    let ctx = match ctx {
        Ok(ctx) => ctx,
        Err(reason @ "account disabled") => {
            return unauthorized("account_disabled", "this account is disabled", reason)
        }
        Err(reason) => return unauthorized("unauthorized", "sign in required", reason),
    };
    if ctx.slicer_printer().is_some() && !is_slicer_route(path) {
        return forbidden(
            "slicer_key",
            "this key only works for slicer uploads".into(),
            "slicer key outside the slicer routes".into(),
        );
    }
    let method = req.method().clone();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned());
    // Unrouted paths fall through to the static files / 404: nothing to guard.
    if let Some(route) = &route {
        if let Some(r) = check_route(&ctx, &method, route, path) {
            return r;
        }
    }
    let ip = peer_ip(req.extensions());
    req.extensions_mut().insert(ctx.clone());
    let resp = next.run(req).await;
    if let Some(route) = route.filter(|_| is_mutating(&method)) {
        audit_request(
            state,
            &ctx,
            ctx.via(),
            &format!("{method} {route}"),
            path,
            resp.status(),
            Some(ip),
        )
        .await;
    }
    resp
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_code_single_use_and_expiry() {
        let t0 = Instant::now();
        let mut c = SetupCode::new("K7QD-2MXP".into(), t0);
        assert_eq!(c.check("WRNG-CODE", t0), Err(SetupCodeError::Wrong));
        assert_eq!(c.check(" k7qd-2mxp ", t0), Ok(()));
        c.mark_used();
        assert_eq!(c.check("K7QD-2MXP", t0), Err(SetupCodeError::Used));

        let fresh = SetupCode::new("K7QD-2MXP".into(), t0);
        let later = t0 + SETUP_CODE_TTL + Duration::from_secs(1);
        assert_eq!(
            fresh.check("K7QD-2MXP", later),
            Err(SetupCodeError::Expired)
        );
        assert_eq!(
            fresh.check("K7QD-2MXP", t0 + SETUP_CODE_TTL - Duration::from_secs(1)),
            Ok(())
        );
    }

    #[test]
    fn deny_log_once_per_window_then_reports_repeats() {
        let ip: IpAddr = "10.0.0.5".parse().expect("ip");
        let t0 = Instant::now();
        let mut log = DenyLog::default();
        assert_eq!(log.should_log(ip, "no credentials", t0), Some(0));
        for _ in 0..3 {
            assert_eq!(log.should_log(ip, "no credentials", t0), None);
        }
        assert_eq!(
            log.should_log(ip, "invalid API key", t0),
            Some(0),
            "other reason logs"
        );
        assert_eq!(
            log.should_log(ip, "no credentials", t0 + DENY_LOG_WINDOW),
            Some(3)
        );
    }

    #[test]
    fn rate_limit_five_fails_then_pause() {
        let ip: IpAddr = "10.0.0.5".parse().expect("ip");
        let other: IpAddr = "10.0.0.6".parse().expect("ip");
        let t0 = Instant::now();
        let mut rl = RateLimiter::default();
        for left in (1..MAX_FAILED_TRIES).rev() {
            assert!(rl.check(ip, t0).is_ok());
            assert_eq!(rl.fail(ip, t0), left);
        }
        assert_eq!(rl.fail(ip, t0), 0);
        let wait = rl
            .check(ip, t0 + Duration::from_secs(1))
            .expect_err("paused");
        assert_eq!(wait, Duration::from_secs(59));
        assert!(rl.check(other, t0).is_ok(), "other IPs unaffected");
        assert!(rl.check(ip, t0 + LOCKOUT).is_ok(), "pause over");
        assert_eq!(
            rl.fail(ip, t0 + LOCKOUT),
            MAX_FAILED_TRIES - 1,
            "counter reset"
        );
        rl.success(ip);
        assert_eq!(rl.fail(ip, t0 + LOCKOUT), MAX_FAILED_TRIES - 1);
    }

    #[test]
    fn bind_rule() {
        // Server mode: the configured address, admin or not (unclaimed servers are gated).
        assert_eq!(
            effective_bind_host("0.0.0.0", false, false, false),
            "0.0.0.0"
        );
        assert_eq!(
            effective_bind_host("0.0.0.0", true, false, false),
            "0.0.0.0"
        );
        assert_eq!(
            effective_bind_host("10.0.0.10", true, false, false),
            "10.0.0.10"
        );
        assert_eq!(
            effective_bind_host("127.0.0.1", false, false, true),
            "127.0.0.1"
        );
        // Desktop: loopback unless an admin exists and the LAN toggle is on.
        assert_eq!(
            effective_bind_host("127.0.0.1", true, true, false),
            "127.0.0.1"
        );
        assert_eq!(
            effective_bind_host("127.0.0.1", false, true, true),
            "127.0.0.1"
        );
        assert_eq!(
            effective_bind_host("127.0.0.1", true, true, true),
            "0.0.0.0"
        );
        assert_eq!(
            effective_bind_host("0.0.0.0", true, true, false),
            "127.0.0.1"
        );
        // Desktop with the 0.0.0.0 default: still loopback before setup / toggle.
        assert_eq!(
            effective_bind_host("0.0.0.0", false, true, true),
            "127.0.0.1"
        );
        assert_eq!(effective_bind_host("0.0.0.0", true, true, true), "0.0.0.0");
        // Headless server with the default: all interfaces even before setup (the
        // router answers only health / info / setup until an admin exists).
        assert_eq!(
            effective_bind_host("0.0.0.0", false, false, false),
            "0.0.0.0"
        );
    }

    fn ctx() -> AuthCtx {
        AuthCtx::local_owner(AuthKind::ApiKey {
            id: 1,
            printer_id: None,
        })
    }

    #[test]
    fn url_tokens_are_scoped_and_short_lived() {
        let t0 = Instant::now();
        let mut g = UrlGrants::default();
        let tok = g
            .issue("/api/printers/1/snapshot", ctx(), t0)
            .expect("issue");
        assert!(tok.starts_with(URL_TOKEN_PREFIX));
        assert!(g.check(&tok, "/api/printers/1/snapshot", t0).is_some());
        assert!(
            g.check(&tok, "/api/printers/2/snapshot", t0).is_none(),
            "other path"
        );
        assert!(g.check(&tok, "/ws/events", t0).is_none(), "other path");
        assert!(
            g.check(&tok, "/api/printers/1/snapshot", t0 + URL_TOKEN_TTL)
                .is_none(),
            "expired"
        );
        assert!(g
            .check("fmu_forged", "/api/printers/1/snapshot", t0)
            .is_none());
        // Expired grants are dropped on the next issue.
        g.issue("/ws/events", ctx(), t0 + URL_TOKEN_TTL)
            .expect("issue");
        assert_eq!(g.by_hash.len(), 1);
    }

    #[test]
    fn url_token_paths() {
        assert!(url_token_path_allowed("/ws/events"));
        assert!(url_token_path_allowed("/api/models-web/img"));
        assert!(!url_token_path_allowed("/api/models-web/search"));
        assert!(url_token_path_allowed("/ws/printers/3/terminal"));
        assert!(url_token_path_allowed("/api/printers/12/snapshot"));
        assert!(url_token_path_allowed("/api/printers/12/files/download"));
        assert!(!url_token_path_allowed("/api/printers"));
        assert!(!url_token_path_allowed("/api/printers/x/snapshot"));
        assert!(!url_token_path_allowed("/api/printers//snapshot"));
        assert!(!url_token_path_allowed("/api/auth/api-keys"));
    }

    #[test]
    fn token_redaction() {
        assert_eq!(
            redact_token("/ws/events?token=fmu_secret"),
            "/ws/events?token=REDACTED"
        );
        assert_eq!(
            redact_token("/api/printers/1/files/download?path=%2Fa&token=fmu_x&inline=true"),
            "/api/printers/1/files/download?path=%2Fa&token=REDACTED&inline=true"
        );
        assert_eq!(redact_token("/api/printers"), "/api/printers");
    }

    #[test]
    fn open_routes() {
        assert!(!needs_auth("/api/health"));
        assert!(!needs_auth("/api/info"));
        assert!(!needs_auth("/api/auth/login"));
        assert!(!needs_auth("/api/auth/setup"));
        assert!(!needs_auth("/api/auth/link"));
        assert!(!needs_auth("/api/auth/link/redeem"));
        assert!(needs_auth("/api/users"));
        assert!(!needs_auth("/assets/index.js"));
        assert!(!needs_auth("/"));
        assert!(needs_auth("/slicer/1/api/files/local"));
        assert!(needs_auth("/api/printers"));
        assert!(needs_auth("/api/auth/logout"));
        assert!(needs_auth("/ws/events"));
        assert!(needs_auth("/ws/printers/1/terminal"));
    }

    #[test]
    fn credential_parsing() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            "a=b; foreman_session=fms_abc; c=d".parse().expect("hv"),
        );
        assert_eq!(session_token(&h).as_deref(), Some("fms_abc"));
        h.insert(header::AUTHORIZATION, "Bearer fms_xyz".parse().expect("hv"));
        assert_eq!(session_token(&h).as_deref(), Some("fms_xyz"));
        assert!(session_cookie("t", false, false).contains("HttpOnly; SameSite=Strict"));
        assert!(!session_cookie("t", false, false).contains("Max-Age"));
        assert!(session_cookie("t", true, false).contains("Max-Age=2592000"));
        assert!(!session_cookie("t", true, false).contains("Secure"));
        assert!(session_cookie("t", true, true).ends_with("; Secure"));
        assert!(clear_session_cookie(true).ends_with("; Secure"));
    }

    #[test]
    fn https_detection() {
        let https = |name: &'static str, value: &str| {
            let mut h = HeaderMap::new();
            h.insert(name, value.parse().expect("hv"));
            is_https(&h)
        };
        assert!(!is_https(&HeaderMap::new()), "plain LAN http");
        assert!(https("x-forwarded-proto", "https"));
        assert!(https("x-forwarded-proto", "https, http"));
        assert!(!https("x-forwarded-proto", "http"));
        assert!(https("forwarded", "for=10.0.0.2;proto=https"));
        assert!(!https("forwarded", "for=10.0.0.2;proto=http"));
        assert!(https("origin", "https://print.example.ts.net"));
        assert!(!https("origin", "http://10.0.0.10:9090"));
    }
}
