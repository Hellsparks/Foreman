//! Foreman Connect over the real router: a fake Prusa printer pairs by code and by
//! settings file, links over the websocket and over HTTP, and runs commands.

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use foreman_core::{
    auth as core_auth,
    domain::{CreatePrinter, FirmwareKind},
    repo,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tower::ServiceExt as _;

use crate::{auth_api_tests::app, state::AppState};

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = match body {
        Some(b) => req
            .header("content-type", "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .expect("request");
    let res = app.clone().oneshot(req).await.expect("response");
    let (st, h) = (res.status(), res.headers().clone());
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .expect("body");
    (st, h, bytes.to_vec())
}

fn json_of(b: &[u8]) -> Value {
    serde_json::from_slice(b).unwrap_or(Value::Null)
}

async fn setup() -> (tempfile::TempDir, Router, AppState, String, i64) {
    let dir = tempfile::TempDir::new().expect("dir");
    let (router, state) = app(&dir, true).await;
    let (_, key) = core_auth::create_api_key(&state.foreman_db.pool, "test")
        .await
        .expect("key");
    let p = repo::printer::create(
        &state.foreman_db.pool,
        CreatePrinter {
            name: "MK4".into(),
            firmware: FirmwareKind::Prusalink,
            primary_url: Some("http://127.0.0.1:8095".into()),
            ..serde_json::from_value(json!({"name": "x", "firmware": "prusalink"})).expect("create")
        },
    )
    .await
    .expect("printer");
    (dir, router, state, key, p.id)
}

#[tokio::test]
async fn pair_by_code_then_http_mode() {
    let (_dir, app, state, key, id) = setup().await;
    let api = [("x-api-key", key.as_str())];

    // The printer asks; it gets a code to show and polls with it.
    let (st, h, _) = call(
        &app,
        "POST",
        "/p/register",
        &[],
        Some(json!({
            "sn": "SN-1", "fingerprint": "fp", "printer_type": "1.4.0", "firmware": "6.6.0"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code = h
        .get("code")
        .and_then(|v| v.to_str().ok())
        .expect("Code header")
        .to_owned();
    let (st, _, _) = call(&app, "GET", "/p/register", &[("Code", &code)], None).await;
    assert_eq!(st, StatusCode::ACCEPTED, "not paired yet");

    // The UI lists it and pairs it with the printer; a wrong code is refused.
    let (st, _, b) = call(&app, "GET", "/api/connect/registrations", &api, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(json_of(&b)[0]["code"], code.as_str());
    assert_eq!(json_of(&b)[0]["serial"], "SN-1");
    let uri = format!("/api/printers/{id}/connect");
    let (st, _, _) = call(&app, "POST", &uri, &api, Some(json!({"code": "NOPE"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, b) = call(&app, "POST", &uri, &api, Some(json!({"code": code}))).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));

    // The printer's next poll gets the token, once.
    let (st, h, _) = call(&app, "GET", "/p/register", &[("Code", &code)], None).await;
    assert_eq!(st, StatusCode::OK);
    let token = h
        .get("token")
        .and_then(|v| v.to_str().ok())
        .expect("Token")
        .to_owned();
    assert_eq!(token.len(), 20);

    // Unknown token: refused; no Foreman login needed with the right one.
    let tel = json!({"temp_bed": 60.1, "target_bed": 60.0,
        "tools": {"0": {"active": true, "nozzle_temp": 215.3, "nozzle_target_temp": 215}}, "state": "IDLE"});
    let (st, _, _) = call(
        &app,
        "POST",
        "/p/telemetry",
        &[("Token", "wrong")],
        Some(tel.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let auth = [("Token", token.as_str()), ("Fingerprint", "fp")];
    let (st, _, _) = call(&app, "POST", "/p/telemetry", &auth, Some(tel.clone())).await;
    assert_eq!(st, StatusCode::NO_CONTENT, "nothing to do");

    let (_, _, b) = call(&app, "GET", &uri, &api, None).await;
    let link = json_of(&b);
    assert_eq!(link["paired"], true);
    assert_eq!(link["link"]["live"], true);
    assert_eq!(link["link"]["mode"], "http");
    let p = repo::printer::get(&state.foreman_db.pool, id)
        .await
        .expect("get");
    assert!(p.connect_linked);

    // A command waits for the printer's next POST, which acknowledges it.
    let hub = std::sync::Arc::clone(&state.driver_manager.connect);
    let run = tokio::spawn(async move { hub.gcode(id, &["G28".into()]).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (st, h, body) = call(&app, "POST", "/p/telemetry", &auth, Some(tel.clone())).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        h.get("content-type").and_then(|v| v.to_str().ok()),
        Some("text/x.gcode")
    );
    assert_eq!(body, b"G28\n");
    let cmd_id: u32 = h
        .get("command-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .expect("Command-Id");
    let (st, _, _) = call(
        &app,
        "POST",
        "/p/events",
        &auth,
        Some(json!({"state": "BUSY", "command_id": cmd_id, "event": "ACCEPTED"})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    run.await.expect("join").expect("accepted");

    // Unlinked: the token stops working.
    let (st, _, _) = call(&app, "DELETE", &uri, &api, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _, _) = call(&app, "POST", "/p/telemetry", &auth, Some(tel)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn existing_settings_file_token_is_kept() {
    let (_dir, app, _state, key, id) = setup().await;
    let api = [("x-api-key", key.as_str())];
    let uri = format!("/api/printers/{id}/connect");
    let tel = json!({"temp_bed": 22.0, "state": "IDLE"});

    for bad in ["short", "has spaces in it here!!", "ÆØÅÆØÅÆØÅÆØÅÆØÅÆØÅ"] {
        let (st, _, _) = call(&app, "POST", &uri, &api, Some(json!({"token": bad}))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
    }
    let token = "AbCdEf0123456789XyZw";
    let auth = [("Token", token), ("Fingerprint", "fp")];
    let (st, _, _) = call(&app, "POST", "/p/telemetry", &auth, Some(tel.clone())).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "not paired yet");

    let (st, _, b) = call(&app, "POST", &uri, &api, Some(json!({"token": token}))).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert!(
        json_of(&b).get("ini").is_none(),
        "the token is not sent back"
    );
    let (st, _, _) = call(&app, "POST", "/p/telemetry", &auth, Some(tel)).await;
    assert_eq!(st, StatusCode::NO_CONTENT, "the printer's own token works");

    // Login needed, like the rest of the pairing routes.
    let (st, _, _) = call(&app, "POST", &uri, &[], Some(json!({"token": token}))).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn settings_file_then_websocket() {
    let (_dir, app, state, key, id) = setup().await;
    let api = [("x-api-key", key.as_str())];
    let uri = format!("/api/printers/{id}/connect");
    let (st, _, b) = call(&app, "POST", &uri, &api, Some(json!({"host": "10.0.0.5"}))).await;
    assert_eq!(st, StatusCode::OK);
    let r = json_of(&b);
    let ini = r["ini"].as_str().expect("ini");
    assert!(ini.contains("[service::connect]\nhostname = 10.0.0.5\nport = 9090\ntls = false\n"));
    // The test server listens on 127.0.0.1 only: the UI is told.
    assert!(r["warning"]
        .as_str()
        .is_some_and(|w| w.contains("127.0.0.1")));
    let token = ini
        .lines()
        .find_map(|l| l.strip_prefix("token = "))
        .expect("token line")
        .to_owned();

    // Serve the router for a real websocket.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let served = app.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, served).await;
    });

    // A bad token is refused at the handshake.
    let mut bad = format!("ws://{addr}/p/ws")
        .into_client_request()
        .expect("req");
    bad.headers_mut()
        .insert("Token", "wrong".parse().expect("h"));
    bad.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        "prusa-connect".parse().expect("h"),
    );
    assert!(tokio_tungstenite::connect_async(bad).await.is_err());

    let mut req = format!("ws://{addr}/p/ws")
        .into_client_request()
        .expect("req");
    req.headers_mut().insert("Token", token.parse().expect("h"));
    req.headers_mut()
        .insert("Fingerprint", "fp".parse().expect("h"));
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        "prusa-connect".parse().expect("h"),
    );
    let (ws, resp) = tokio_tungstenite::connect_async(req).await.expect("ws");
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some("prusa-connect")
    );
    let (mut tx, mut rx) = ws.split();
    tx.send(Message::Text(
        json!({"tools": {"0": {"active": true, "nozzle_temp": 25.0}}, "temp_bed": 24.0,
               "dialog_id": 7, "state": "ATTENTION"})
        .to_string()
        .into(),
    ))
    .await
    .expect("telemetry");

    // The fake printer: ACCEPTED then FINISHED for G-code, FINISHED for JSON.
    let printer = tokio::spawn(async move {
        let mut got = Vec::new();
        while let Some(Ok(m)) = rx.next().await {
            let Message::Binary(f) = m else { continue };
            let id =
                u32::from_str_radix(std::str::from_utf8(&f[1..9]).expect("hex"), 16).expect("id");
            got.push(String::from_utf8_lossy(&f).to_string());
            let reply = |e: &str| {
                Message::Text(
                    json!({"state": "IDLE", "command_id": id, "event": e})
                        .to_string()
                        .into(),
                )
            };
            if f[0] == b'G' {
                tx.send(reply("ACCEPTED")).await.expect("send");
            }
            tx.send(reply("FINISHED")).await.expect("send");
            if got.len() == 2 {
                break;
            }
        }
        got
    });
    let hub = std::sync::Arc::clone(&state.driver_manager.connect);
    for _ in 0..50 {
        if hub.is_live(id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, _, b) = call(&app, "GET", &uri, &api, None).await;
    assert_eq!(json_of(&b)["link"]["mode"], "websocket");
    hub.gcode(id, &["G91".into(), "G1 Z5 F600".into(), "G90".into()])
        .await
        .expect("jog");
    hub.execute(
        id,
        foreman_core::drivers::prusa_connect::dialog_action(7, "Continue"),
    )
    .await
    .expect("dialog");
    let got = printer.await.expect("printer");
    assert!(
        got[0].starts_with('G') && got[0].ends_with("G91\nG1 Z5 F600\nG90\n"),
        "{got:?}"
    );
    assert!(
        got[1].starts_with('J') && got[1].contains("\"DIALOG_ACTION\""),
        "{got:?}"
    );
}

#[tokio::test]
async fn only_prusa_printers_pair() {
    let (_dir, app, state, key, _) = setup().await;
    let k = repo::printer::create(
        &state.foreman_db.pool,
        serde_json::from_value(json!({"name": "V0", "firmware": "moonraker"})).expect("create"),
    )
    .await
    .expect("klipper");
    let (st, _, _) = call(
        &app,
        "POST",
        &format!("/api/printers/{}/connect", k.id),
        &[("x-api-key", key.as_str())],
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    // The UI routes need a Foreman login; the printer routes don't.
    let (st, _, _) = call(&app, "GET", "/api/connect/registrations", &[], None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _, _) = call(&app, "POST", "/p/register", &[], Some(json!({"sn": "x"}))).await;
    assert_eq!(st, StatusCode::OK);
}

/// MK4-emu, 2026-12-06: the print-start dialog came over Connect as a code only
/// (13805, buttons Change / Ok / Abort). It becomes an Attention item with Prusa's
/// text, the code with its help link and Foreman's context; Foreman answers nothing
/// by itself (the printer's next poll gets no command).
#[tokio::test]
async fn code_only_dialog_becomes_an_attention_item_and_is_never_answered() {
    use foreman_core::events::{PrinterState, PrinterStatus, ServerEvent};
    let (_dir, app, state, key, id) = setup().await;
    state
        .driver_manager
        .set_dialog_context(std::sync::Arc::new(
            crate::printer_dialogs::ForemanDialogContext::new(state.clone()),
        ))
        .await;
    let api = [("x-api-key", key.as_str())];
    let token = "AbCdEf0123456789XyZw";
    let auth = [("Token", token), ("Fingerprint", "fp")];
    let uri = format!("/api/printers/{id}/connect");
    let (st, _, _) = call(&app, "POST", &uri, &api, Some(json!({"token": token}))).await;
    assert_eq!(st, StatusCode::OK);

    // The printer shows the dialog (STATE_CHANGED with only a code).
    let ev = json!({"data": {"code": "13805", "buttons": ["Change", "Ok", "Abort"]},
        "dialog_id": 1518091718u32, "state": "ATTENTION", "event": "STATE_CHANGED"});
    let (st, _, _) = call(&app, "POST", "/p/events", &auth, Some(ev)).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let view = state.driver_manager.connect.view(id).expect("view");
    let d = view.dialog.clone().expect("dialog");
    assert_eq!(
        d.text.as_deref(),
        Some("A filament specified in the G-code is either not loaded or wrong type.")
    );

    // What the PrusaLink driver publishes with that view laid over its poll.
    let status = PrinterStatus {
        state: PrinterState::Idle,
        filename: Some("Foreman_mk4_tiny.gcode".into()),
        printer_material: Some(String::new()),
        gcode: None,
        motion: None,
        waiting_at_printer: true,
        display_message: Some(d.summary()),
        dialog: Some(Box::new(d)),
        ..Default::default()
    };
    let _ = state.bus_tx.send(ServerEvent::PrinterStatus {
        printer_id: id,
        status,
    });
    let mut item = Value::Null;
    for _ in 0..40 {
        let (_, _, b) = call(&app, "GET", "/api/attention", &api, None).await;
        if let Some(i) = json_of(&b).as_array().and_then(|a| {
            a.iter()
                .find(|i| i["kind"] == "waiting" && i["printer_id"] == id)
        }) {
            item = i.clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        item["title"], "MK4 is waiting for an answer on its screen",
        "{item}"
    );
    let body = item["body"].as_str().unwrap_or("");
    assert_eq!(
        body.lines().collect::<Vec<_>>(),
        [
            "Warning: A filament specified in the G-code is either not loaded or wrong type.",
            "Code 13805: https://help.prusa3d.com/en/13805",
            "Foreman_mk4_tiny.gcode names no filament · Foreman has no spool assigned on tool 0 · the printer reports no filament loaded",
        ],
        "{body}"
    );

    // Nothing was sent to the printer: its next poll gets no command.
    let tel = json!({"temp_bed": 22.0, "dialog_id": 1518091718u32, "state": "ATTENTION"});
    let (st, _, b) = call(&app, "POST", "/p/telemetry", &auth, Some(tel)).await;
    assert_eq!(
        st,
        StatusCode::NO_CONTENT,
        "{}",
        String::from_utf8_lossy(&b)
    );
}
