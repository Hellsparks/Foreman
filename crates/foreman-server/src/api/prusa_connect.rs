//! Foreman Connect: the routes a Prusa printer calls when Foreman is its Connect
//! server (`/p/*`, no Foreman login: the printer proves itself with its Connect
//! token), and the routes the UI pairs and unlinks printers with.
//! Protocol and session handling: `foreman_core::drivers::prusa_connect`.

use axum::{
    extract::{
        ws::{Message, WebSocket},
        Path, State, WebSocketUpgrade,
    },
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foreman_core::{
    domain::FirmwareKind,
    drivers::prusa_connect::{new_token, settings_ini, ConnectHub, LinkMode},
    error::AppError,
    repo,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tracing::{debug, info, trace};

use crate::state::AppState;

/// Largest message a printer sends (telemetry, an INFO event with its storages).
const MAX_PRINTER_MESSAGE: usize = 64 * 1024;
/// Ping a quiet websocket this often (the printer answers with a pong).
const WS_PING: Duration = Duration::from_secs(20);

fn hub(state: &AppState) -> &Arc<ConnectHub> {
    &state.driver_manager.connect
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn app_error(e: AppError) -> Response {
    let status = match &e {
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error(status, e.to_string())
}

/// The printer the request's `Token` header belongs to.
async fn printer_of(state: &AppState, headers: &HeaderMap) -> Result<i64, Box<Response>> {
    let Some(token) = header(headers, "token") else {
        return Err(Box::new(StatusCode::UNAUTHORIZED.into_response()));
    };
    match repo::printer::by_connect_token(&state.foreman_db.pool, token).await {
        Ok(Some(id)) => Ok(id),
        Ok(None) => {
            debug!(
                fingerprint = header(headers, "fingerprint").unwrap_or("-"),
                "connect: unknown token"
            );
            Err(Box::new(StatusCode::FORBIDDEN.into_response()))
        }
        Err(e) => Err(Box::new(app_error(e))),
    }
}

// ---------------------------------------------------------------------------
// Printer side: /p/*
// ---------------------------------------------------------------------------

/// `POST /p/register`: a printer asks to be added; it shows the code we return.
pub async fn register(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    match hub(&state).register(&body) {
        Ok(code) => {
            let field = |k: &str| {
                body.get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or("-")
                    .to_owned()
            };
            let (sn, printer_type) = (field("sn"), field("printer_type"));
            info!(%sn, %printer_type, "connect: printer asks to be paired");
            let mut r = StatusCode::OK.into_response();
            if let Ok(v) = HeaderValue::from_str(&code) {
                r.headers_mut().insert("Code", v);
            }
            r
        }
        Err(e) => app_error(e),
    }
}

/// `GET /p/register` (header `Code`): `200` + `Token` once paired, else `202`.
pub async fn register_poll(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(code) = header(&headers, "code") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match hub(&state).poll_registration(code) {
        Some(token) => {
            let mut r = StatusCode::OK.into_response();
            if let Ok(v) = HeaderValue::from_str(&token) {
                r.headers_mut().insert("Token", v);
            }
            r
        }
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// `POST /p/telemetry` and `POST /p/events` (HTTP firmware): take the message,
/// answer with the next command if one waits.
pub async fn http_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let id = match printer_of(&state, &headers).await {
        Ok(id) => id,
        Err(r) => return *r,
    };
    if body.len() > MAX_PRINTER_MESSAGE {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    match serde_json::from_slice::<Value>(&body) {
        Ok(v) => hub(&state).on_message(id, LinkMode::Http, &v),
        Err(e) => {
            debug!(printer_id = id, "connect: unreadable message: {e}");
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    match hub(&state).take_http_command(id) {
        None => StatusCode::NO_CONTENT.into_response(),
        Some((cmd_id, cmd)) => {
            let mut r = (StatusCode::OK, cmd.body()).into_response();
            let h = r.headers_mut();
            h.insert("Command-Id", HeaderValue::from(cmd_id));
            h.insert(
                axum::http::header::CONTENT_TYPE,
                HeaderValue::from_static(cmd.content_type()),
            );
            r
        }
    }
}

/// `GET /p/ws`: the websocket of a printer (subprotocol `prusa-connect`).
pub async fn ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let id = match printer_of(&state, &headers).await {
        Ok(id) => id,
        Err(r) => return *r,
    };
    let hub = Arc::clone(hub(&state));
    upgrade
        .protocols(["prusa-connect"])
        .max_message_size(MAX_PRINTER_MESSAGE)
        .on_upgrade(move |socket| run_ws(socket, hub, id))
}

async fn run_ws(socket: WebSocket, hub: Arc<ConnectHub>, printer_id: i64) {
    info!(printer_id, "connect: printer linked (websocket)");
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    hub.ws_opened(printer_id, tx);
    let mut ping = tokio::time::interval(WS_PING);
    ping.tick().await;
    loop {
        tokio::select! {
            frame = rx.recv() => {
                let Some(frame) = frame else { break };
                if sink.send(Message::Binary(frame.into())).await.is_err() {
                    break;
                }
            }
            _ = ping.tick() => {
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(t))) => message(&hub, printer_id, t.as_bytes()),
                Some(Ok(Message::Binary(b))) => message(&hub, printer_id, &b),
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    debug!(printer_id, "connect: websocket error: {e}");
                    break;
                }
            },
        }
    }
    hub.ws_closed(printer_id);
    info!(printer_id, "connect: printer link closed");
}

fn message(hub: &ConnectHub, printer_id: i64, bytes: &[u8]) {
    // RUST_LOG=foreman_server::api::prusa_connect=trace shows what the printer sends.
    trace!(printer_id, msg = %String::from_utf8_lossy(bytes), "connect: websocket message");
    match serde_json::from_slice::<Value>(bytes) {
        Ok(v) => hub.on_message(printer_id, LinkMode::Websocket, &v),
        Err(e) => debug!(printer_id, "connect: unreadable message: {e}"),
    }
}

// ---------------------------------------------------------------------------
// UI side: /api/printers/{id}/connect, /api/connect/*
// ---------------------------------------------------------------------------

/// Foreman's address as the printer sees it: the local address of the route to
/// the printer (no packet is sent), else the configured host.
fn address_towards(printer_url: Option<&str>, fallback: &str) -> String {
    let host = printer_url
        .and_then(|u| reqwest::Url::parse(u).ok())
        .and_then(|u| u.host_str().map(str::to_owned));
    let routed = host.and_then(|h| {
        let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        sock.connect((h.as_str(), 9)).ok()?;
        sock.local_addr().ok().map(|a| a.ip())
    });
    match routed {
        Some(ip) if !ip.is_loopback() && !ip.is_unspecified() => ip.to_string(),
        _ => fallback.to_owned(),
    }
}

/// Where the printer should reach Foreman, and why it may not.
fn foreman_address(state: &AppState, printer_url: Option<&str>) -> (String, u16, Option<String>) {
    let info = &state.info;
    let host = address_towards(printer_url, &info.hostname);
    let bind = info.bind.borrow().clone();
    let warning = matches!(bind.as_str(), "127.0.0.1" | "localhost" | "::1").then(|| {
        "Foreman listens on this computer only (127.0.0.1): the printer can't reach it. \
         Set Foreman to listen on the network first."
            .to_owned()
    });
    (host, info.port, warning)
}

async fn prusa_printer(
    state: &AppState,
    id: i64,
) -> Result<foreman_core::domain::Printer, Box<Response>> {
    let p = repo::printer::get(&state.foreman_db.pool, id)
        .await
        .map_err(|e| Box::new(app_error(e)))?;
    if p.firmware != FirmwareKind::Prusalink {
        return Err(Box::new(error(
            StatusCode::BAD_REQUEST,
            "Foreman Connect is for Prusa printers (PrusaLink) only",
        )));
    }
    Ok(p)
}

/// `GET /api/printers/{id}/connect`: paired, live, and the address to use.
pub async fn link_state(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let p = match prusa_printer(&state, id).await {
        Ok(p) => p,
        Err(r) => return *r,
    };
    let (host, port, warning) = foreman_address(&state, p.primary_url.as_deref());
    Json(json!({
        "paired": p.connect_linked,
        "link": hub(&state).link_info(id),
        "host": host,
        "port": port,
        "warning": warning,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct PairBody {
    /// The code on the printer's screen ("Add printer to Connect"); without it a
    /// token for the settings file is made.
    pub code: Option<String>,
    /// Foreman's address for the settings file (default: as the printer sees it).
    pub host: Option<String>,
    /// The token in a settings file the printer already loaded (from another Foreman
    /// install, or a reinstall): keep it instead of issuing a new one, so the printer
    /// links without a trip to its screen.
    pub token: Option<String>,
}

/// A token Foreman would have issued: letters and digits, 16 to 64 long.
fn valid_token(t: &str) -> bool {
    (16..=64).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `POST /api/printers/{id}/connect`: pair the printer. With `code`: the printer
/// waiting with that code gets its token on its next poll. Without: a new token
/// in a `prusa_printer_settings.ini` for the printer's USB drive (shown once). With
/// `token`: the token of a settings file the printer already has is kept.
/// Each replaces an earlier pairing.
pub async fn pair(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<PairBody>,
) -> Response {
    let p = match prusa_printer(&state, id).await {
        Ok(p) => p,
        Err(r) => return *r,
    };
    if let Some(token) = body.token.as_deref().map(str::trim) {
        if !valid_token(token) {
            return error(
                StatusCode::BAD_REQUEST,
                "token: the `token = ` value of the printer's settings file (letters and digits)",
            );
        }
        if let Err(e) =
            repo::printer::set_connect_token(&state.foreman_db.pool, id, Some(token)).await
        {
            return app_error(e);
        }
        hub(&state).forget(id);
        info!(
            printer_id = id,
            "connect: paired with the printer's existing token"
        );
        return Json(json!({ "paired": true })).into_response();
    }
    let token = match new_token() {
        Ok(t) => t,
        Err(e) => return app_error(e),
    };
    let pool = &state.foreman_db.pool;
    if let Some(code) = body
        .code
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        // Check the code before replacing the stored token.
        if !hub(&state)
            .pending_registrations()
            .iter()
            .any(|r| r.code.eq_ignore_ascii_case(code))
        {
            return error(
                StatusCode::BAD_REQUEST,
                "no printer is waiting with that code (it is shown on the printer's screen \
                 after \"Add printer\" in its Connect menu)",
            );
        }
        if let Err(e) = repo::printer::set_connect_token(pool, id, Some(&token)).await {
            return app_error(e);
        }
        hub(&state).forget(id);
        return match hub(&state).pair(code, &token) {
            Ok(r) => {
                info!(
                    printer_id = id,
                    sn = r.serial.as_deref().unwrap_or("-"),
                    "connect: paired by code"
                );
                Json(json!({ "paired": true, "serial": r.serial })).into_response()
            }
            Err(e) => app_error(e),
        };
    }
    if let Err(e) = repo::printer::set_connect_token(pool, id, Some(&token)).await {
        return app_error(e);
    }
    hub(&state).forget(id);
    let (auto_host, port, warning) = foreman_address(&state, p.primary_url.as_deref());
    let host = body
        .host
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .unwrap_or(auto_host);
    info!(printer_id = id, %host, port, "connect: token issued for a settings file");
    Json(json!({
        "paired": true,
        "ini": settings_ini(&host, port, &token),
        "host": host,
        "port": port,
        "warning": warning,
    }))
    .into_response()
}

/// `DELETE /api/printers/{id}/connect`: unlink (the printer's token stops working).
pub async fn unlink(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    if let Err(e) = repo::printer::set_connect_token(&state.foreman_db.pool, id, None).await {
        return app_error(e);
    }
    hub(&state).forget(id);
    info!(printer_id = id, "connect: unlinked");
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /api/connect/registrations`: printers waiting to be paired by code.
pub async fn registrations(State(state): State<AppState>) -> Response {
    Json(hub(&state).pending_registrations()).into_response()
}
