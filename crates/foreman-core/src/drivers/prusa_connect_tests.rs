//! Foreman Connect: messages shaped as Prusa-Firmware-Buddy `src/connect/render.cpp`
//! renders them, and a mock printer answering commands like `planner.cpp`.

use super::*;
use serde_json::json;

fn telemetry_idle() -> Value {
    json!({
        "temp_bed": 24.8, "target_bed": 60.0, "speed": 100, "flow": 95,
        "axis_x": 12.5, "axis_y": -4.0, "axis_z": 2.25,
        "tools": { "0": { "type": "FFF_PRINT_HEAD", "active": true, "nozzle_temp": 31.2,
                          "nozzle_target_temp": 215, "heatbreak_fan_rpm": 0, "print_fan_rpm": 1200 } },
        "state": "IDLE"
    })
}

#[test]
fn telemetry_fills_the_view() {
    let mut v = ConnectView::default();
    v.apply(&telemetry_idle());
    assert_eq!(v.state, "IDLE");
    assert_eq!(
        v.nozzle,
        Some(TempReading {
            actual: 31.2,
            target: 215.0
        })
    );
    assert_eq!(
        v.bed,
        Some(TempReading {
            actual: 24.8,
            target: 60.0
        })
    );
    assert_eq!(v.axis, [Some(12.5), Some(-4.0), Some(2.25)]);
    assert_eq!(v.print_fan_rpm, Some(1200.0));
    // A null target is "off".
    v.apply(&json!({"tools": {"0": {"active": true, "nozzle_temp": 30.0, "nozzle_target_temp": null}}, "state": "IDLE"}));
    assert_eq!(
        v.nozzle,
        Some(TempReading {
            actual: 30.0,
            target: 0.0
        })
    );
    // Printing: progress in percent, job id.
    v.apply(&json!({"job_id": 7, "time_printing": 60, "progress": 42, "state": "PRINTING"}));
    assert_eq!(
        (v.job_id, v.progress, v.state.as_str()),
        (Some(7), Some(0.42), "PRINTING")
    );
}

#[test]
fn dialogs_come_and_go() {
    let mut v = ConnectView::default();
    // STATE_CHANGED with the dialog's text and buttons.
    v.apply(&json!({
        "data": {"code": "04101", "title": "Filament runout", "text": "Load filament", "buttons": ["Continue", "Abort"]},
        "dialog_id": 3, "state": "ATTENTION", "event": "STATE_CHANGED"
    }));
    let d = v.dialog.clone().expect("dialog");
    assert_eq!(
        d,
        PrinterDialog {
            id: 3,
            code: Some("04101".into()),
            title: Some("Filament runout".into()),
            text: Some("Load filament".into()),
            buttons: vec!["Continue".into(), "Abort".into()],
            help_url: Some("https://help.prusa3d.com/en/04101".into()),
        }
    );
    // Telemetry keeps the dialog while its id is there.
    v.apply(&json!({"dialog_id": 3, "state": "ATTENTION"}));
    assert_eq!(v.dialog.as_ref().map(|d| d.buttons.len()), Some(2));
    // Without a dialog id, it is gone; back with the same id, it has its buttons again.
    v.apply(&json!({"state": "ATTENTION", "command_id": 5, "event": "FINISHED"}));
    assert_eq!(v.dialog, None);
    v.apply(&json!({"dialog_id": 3, "state": "ATTENTION"}));
    assert_eq!(v.dialog.as_ref().map(|d| d.buttons.len()), Some(2));
    v.apply(&json!({"state": "IDLE"}));
    assert_eq!(v.dialog, None);
    // A new dialog id starts empty until its event comes.
    v.apply(&json!({"dialog_id": 4, "state": "ATTENTION"}));
    assert_eq!(
        v.dialog.as_ref().map(|d| (d.id, d.buttons.len())),
        Some((4, 0))
    );
}

/// MK4-emu, 2026-12-06: the print-start dialog came as a code only.
#[test]
fn code_only_dialog_gets_prusas_text_and_help_link() {
    let mut v = ConnectView::default();
    v.apply(&json!({
        "data": {"code": "13805", "buttons": ["Change", "Ok", "Abort"]},
        "dialog_id": 1518091718u32, "state": "ATTENTION", "event": "STATE_CHANGED"
    }));
    let d = v.dialog.clone().expect("dialog");
    assert_eq!(d.title.as_deref(), Some("Warning"));
    assert_eq!(
        d.text.as_deref(),
        Some("A filament specified in the G-code is either not loaded or wrong type.")
    );
    assert_eq!(
        d.help_url.as_deref(),
        Some("https://help.prusa3d.com/en/13805")
    );
    assert_eq!(d.buttons, ["Change", "Ok", "Abort"]);
    // A code not in Prusa's list: no text, the code and link stay.
    let mut v = ConnectView::default();
    v.apply(&json!({
        "data": {"code": "13999", "buttons": ["Ok"]},
        "dialog_id": 2, "state": "ATTENTION", "event": "STATE_CHANGED"
    }));
    let d = v.dialog.clone().expect("dialog");
    assert_eq!((d.title.clone(), d.text.clone()), (None, None));
    assert_eq!(d.summary(), "Printer message #13999");
    assert_eq!(
        d.help_url.as_deref(),
        Some("https://help.prusa3d.com/en/13999")
    );
}

#[test]
fn info_event_gives_identity_and_prusalink_password() {
    let mut v = ConnectView::default();
    v.apply(
        &json!({"data": {"firmware": "6.6.0+15528", "printer_type": "1.4.0", "sn": "SN123",
        "api_key": "pl-pass", "storages": []}, "state": "IDLE", "event": "INFO"}),
    );
    assert_eq!(v.firmware.as_deref(), Some("6.6.0+15528"));
    assert_eq!(v.printer_type.as_deref(), Some("1.4.0"));
    assert_eq!(v.serial.as_deref(), Some("SN123"));
    assert_eq!(v.prusalink_password.as_deref(), Some("pl-pass"));
}

#[test]
fn frames_chunks_and_ini() {
    let f = Outbound::Gcode("G28\n".into()).ws_frame(0x2A);
    assert_eq!(&f[..9], b"G0000002A");
    assert_eq!(&f[9..], b"G28\n");
    let j = dialog_action(3, "Continue").ws_frame(1);
    assert_eq!(j[0], b'J');
    let body: Value = serde_json::from_slice(&j[9..]).expect("json");
    assert_eq!(body["command"], "DIALOG_ACTION");
    assert_eq!(body["kwargs"]["dialog_id"], 3);
    assert_eq!(body["kwargs"]["button"], "Continue");

    let lines: Vec<String> = (0..200).map(|i| format!("G1 X{i}")).collect();
    let chunks = gcode_chunks(&lines).expect("chunks");
    assert!(chunks.len() > 1);
    assert!(chunks.iter().all(|c| c.body().len() <= MAX_COMMAND_BYTES));
    let joined: String = chunks
        .iter()
        .map(|c| String::from_utf8(c.body()).expect("utf8"))
        .collect();
    assert_eq!(joined.lines().count(), 200);
    assert!(gcode_chunks(&["  ".into()]).is_err());

    let ini = settings_ini("10.0.0.10", 9090, "abc");
    assert!(ini.contains(
        "[service::connect]\nhostname = 10.0.0.10\nport = 9090\ntls = false\ntoken = abc\n"
    ));
    assert_eq!(new_token().expect("token").len(), TOKEN_LEN);
}

/// A websocket printer: answers each command frame like the firmware's planner.
/// G-code: ACCEPTED, then FINISHED after `run_ms`; `M999`: REJECTED.
fn mock_ws_printer(
    hub: Arc<ConnectHub>,
    pid: i64,
    run_ms: u64,
) -> Arc<std::sync::Mutex<Vec<String>>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    hub.ws_opened(pid, tx);
    hub.on_message(pid, LinkMode::Websocket, &telemetry_idle());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut busy_until: Option<Instant> = None;
        while let Some(frame) = rx.recv().await {
            let id = u32::from_str_radix(std::str::from_utf8(&frame[1..9]).expect("hex"), 16)
                .expect("id");
            let body = String::from_utf8_lossy(&frame[9..]).to_string();
            log.lock()
                .expect("log")
                .push(format!("{}{}", frame[0] as char, body.trim()));
            let ev = |e: &str, reason: Option<&str>| {
                let mut m = json!({"state": "IDLE", "command_id": id, "event": e});
                if let Some(r) = reason {
                    m["reason"] = json!(r);
                }
                m
            };
            if busy_until.is_some_and(|t| Instant::now() < t) {
                hub.on_message(
                    pid,
                    LinkMode::Websocket,
                    &ev("REJECTED", Some("Processing other command")),
                );
                continue;
            }
            if body.contains("M999") {
                hub.on_message(pid, LinkMode::Websocket, &ev("REJECTED", Some("nope")));
                continue;
            }
            match frame[0] {
                b'G' => {
                    hub.on_message(pid, LinkMode::Websocket, &ev("ACCEPTED", None));
                    busy_until = Some(Instant::now() + Duration::from_millis(run_ms));
                    let hub2 = Arc::clone(&hub);
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(run_ms)).await;
                        hub2.on_message(
                            pid,
                            LinkMode::Websocket,
                            &json!({"state": "IDLE", "command_id": id, "event": "FINISHED"}),
                        );
                    });
                }
                _ => hub.on_message(pid, LinkMode::Websocket, &ev("FINISHED", None)),
            }
        }
    });
    seen
}

#[tokio::test]
async fn commands_run_one_at_a_time_over_the_websocket() {
    let hub = Arc::new(ConnectHub::new());
    let seen = mock_ws_printer(Arc::clone(&hub), 1, 150);
    assert!(hub.is_live(1));
    // Three jogs in a row: none is refused, each waits for the one before.
    let t0 = Instant::now();
    for x in [1, 2, 3] {
        hub.gcode(1, &["G91".into(), format!("G1 X{x}"), "G90".into()])
            .await
            .expect("jog");
    }
    assert!(
        t0.elapsed() >= Duration::from_millis(250),
        "waited for the earlier jogs"
    );
    hub.execute(1, dialog_action(3, "Continue"))
        .await
        .expect("dialog");
    let err = hub.gcode(1, &["M999".into()]).await.expect_err("refused");
    assert!(err.to_string().contains("nope"), "{err}");
    let log = seen.lock().expect("log").clone();
    assert_eq!(log[0], "GG91\nG1 X1\nG90");
    assert!(log
        .iter()
        .any(|l| l.starts_with("J{") && l.contains("DIALOG_ACTION")));
    assert!(!log.iter().any(|l| l.contains("Processing other")));
}

#[tokio::test]
async fn http_mode_hands_commands_out_with_the_next_post() {
    let hub = Arc::new(ConnectHub::new());
    hub.on_message(2, LinkMode::Http, &telemetry_idle());
    let h = Arc::clone(&hub);
    let run = tokio::spawn(async move { h.gcode(2, &["G28".into()]).await });
    // The printer's next POST picks the command up and acknowledges it.
    let mut got = None;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        if let Some(c) = hub.take_http_command(2) {
            got = Some(c);
            break;
        }
    }
    let (id, cmd) = got.expect("command handed out");
    assert_eq!(cmd, Outbound::Gcode("G28\n".into()));
    assert_eq!(cmd.content_type(), "text/x.gcode");
    hub.on_message(
        2,
        LinkMode::Http,
        &json!({"state": "BUSY", "command_id": id, "event": "ACCEPTED"}),
    );
    run.await.expect("join").expect("accepted");
    assert_eq!(hub.link_info(2).mode, Some(LinkMode::Http));
}

#[tokio::test]
async fn not_linked_or_disconnected_fails_clearly() {
    let hub = Arc::new(ConnectHub::new());
    let e = hub.gcode(9, &["G28".into()]).await.expect_err("not linked");
    assert!(e.to_string().contains("Foreman Connect"), "{e}");
    // A websocket that never answers, then closes: the command fails at once.
    let (tx, _rx) = mpsc::unbounded_channel();
    hub.ws_opened(3, tx);
    let h = Arc::clone(&hub);
    let run = tokio::spawn(async move { h.gcode(3, &["G28".into()]).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    hub.ws_closed(3);
    let e = run.await.expect("join").expect_err("closed");
    assert!(e.to_string().contains("disconnected"), "{e}");
    assert!(!hub.is_live(3));
}

#[test]
fn registration_and_pairing() {
    let hub = ConnectHub::new();
    let code = hub
        .register(&json!({"sn": "SN1", "fingerprint": "fp1", "printer_type": "1.4.0", "firmware": "6.6.0"}))
        .expect("code");
    assert_eq!(code.len(), 8);
    assert_eq!(hub.pending_registrations().len(), 1);
    assert_eq!(hub.poll_registration(&code), None, "not paired yet");
    assert!(hub.pair("WRONG", "tok").is_err());
    let r = hub.pair(&code.to_lowercase(), "tok").expect("paired");
    assert_eq!(r.serial.as_deref(), Some("SN1"));
    assert!(hub.pending_registrations().is_empty());
    assert_eq!(hub.poll_registration(&code).as_deref(), Some("tok"));
    assert_eq!(hub.poll_registration(&code), None, "handed out once");
    // The same printer asking again replaces its earlier request.
    let a = hub.register(&json!({"fingerprint": "fp2"})).expect("a");
    let b = hub.register(&json!({"fingerprint": "fp2"})).expect("b");
    assert_ne!(a, b);
    assert_eq!(hub.pending_registrations().len(), 1);
}
