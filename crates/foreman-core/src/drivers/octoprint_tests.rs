use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn flags(v: Value) -> Flags {
    Flags::parse(&v)
}

fn current(flags: Value, completion: Option<f64>) -> Value {
    json!({
        "state": {"text": "x", "flags": flags},
        "job": {"file": {"name": "cube.gcode", "path": "parts/cube.gcode"},
                "filament": {"tool0": {"length": 1200.0, "volume": 2.9}, "tool1": {"length": 300.0}}},
        "progress": {"completion": completion, "printTime": 60, "printTimeLeft": 540},
        "temps": [
            {"time": 1, "tool0": {"actual": 20.0, "target": 0.0}, "bed": {"actual": 20.0, "target": 0.0}},
            {"time": 2, "tool0": {"actual": 210.0, "target": 215.0}, "bed": {"actual": 60.0, "target": 60.0}}
        ]
    })
}

const PRINTING: &str = r#"{"operational": true, "printing": true, "ready": false}"#;
const IDLE: &str = r#"{"operational": true, "ready": true}"#;

fn v(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

#[test]
fn state_mapping() {
    assert_eq!(map_state(flags(v(IDLE))), PrinterState::Idle);
    assert_eq!(map_state(flags(v(PRINTING))), PrinterState::Printing);
    for f in ["cancelling", "finishing", "resuming"] {
        assert_eq!(
            map_state(flags(json!({"operational": true, f: true}))),
            PrinterState::Printing,
            "{f}"
        );
    }
    for f in ["paused", "pausing"] {
        assert_eq!(
            map_state(flags(json!({"operational": true, f: true}))),
            PrinterState::Paused,
            "{f}"
        );
    }
    assert_eq!(
        map_state(flags(json!({"closedOrError": true}))),
        PrinterState::Offline
    );
    assert_eq!(
        map_state(flags(json!({"closedOrError": true, "error": true}))),
        PrinterState::Error
    );
}

#[test]
fn current_message_fills_the_status() {
    let mut s = OctoState::default();
    assert_eq!(s.to_status().state, PrinterState::Offline, "not synced yet");
    s.apply_current(&current(v(PRINTING), Some(25.0)), Instant::now());
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Printing);
    assert_eq!(st.filename.as_deref(), Some("parts/cube.gcode"));
    assert_eq!(st.progress, Some(0.25));
    assert_eq!(st.remaining_time, Some(540));
    assert_eq!(st.print_duration, Some(60.0));
    assert_eq!(
        st.nozzle.map(|t| (t.actual, t.target)),
        Some((210.0, 215.0))
    );
    assert_eq!(st.bed.map(|t| t.target), Some(60.0));
    assert_eq!(st.tool_estimates_mm, [1200.0, 300.0]);
}

#[test]
fn tool_estimates_by_index() {
    assert_eq!(
        tool_estimates(&json!({"tool1": {"length": 5.0}, "tool0": {"length": 7.0}})),
        [7.0, 5.0]
    );
    assert_eq!(
        tool_estimates(&json!({"tool2": {"length": 3.0}})),
        [0.0, 0.0, 3.0]
    );
    assert!(tool_estimates(&json!({})).is_empty());
}

#[test]
fn idle_waits_for_the_end_event() {
    let t0 = Instant::now();
    let mut s = OctoState::default();
    s.apply_current(&current(v(PRINTING), Some(40.0)), t0);
    // Operational before PrintCancelled arrives: still printing.
    s.apply_current(&current(v(IDLE), Some(40.0)), t0 + Duration::from_secs(1));
    assert_eq!(s.to_status().state, PrinterState::Printing);
    s.apply_event("PrintCancelled", &json!({}), t0 + Duration::from_secs(2));
    s.apply_event(
        "PrintFailed",
        &json!({"reason": "cancelled"}),
        t0 + Duration::from_secs(2),
    );
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Idle);
    assert_eq!(st.print_end, Some(PrintEnd::Cancelled));
    assert!(!st.print_end_guessed);

    // Next print clears it; a finished one ends Complete.
    s.apply_event("PrintStarted", &json!({}), t0 + Duration::from_secs(3));
    s.apply_current(
        &current(v(PRINTING), Some(1.0)),
        t0 + Duration::from_secs(3),
    );
    assert_eq!(s.to_status().print_end, None);
    s.apply_event("PrintDone", &json!({}), t0 + Duration::from_secs(4));
    s.apply_current(&current(v(IDLE), Some(100.0)), t0 + Duration::from_secs(4));
    assert_eq!(s.to_status().state, PrinterState::Idle);
    assert_eq!(s.to_status().print_end, Some(PrintEnd::Complete));

    // A failure carries its reason.
    s.apply_event("PrintStarted", &json!({}), t0 + Duration::from_secs(5));
    s.apply_event(
        "PrintFailed",
        &json!({"reason": "error", "error": "Thermal runaway"}),
        t0 + Duration::from_secs(6),
    );
    assert_eq!(s.to_status().print_end, Some(PrintEnd::Error));
    assert_eq!(
        s.to_status().print_message.as_deref(),
        Some("Thermal runaway")
    );
}

#[test]
fn a_new_print_does_not_inherit_the_last_100_percent() {
    let t0 = Instant::now();
    let mut s = OctoState::default();
    s.apply_current(&current(v(PRINTING), Some(90.0)), t0);
    s.apply_event("PrintDone", &json!({}), t0);
    s.apply_current(&current(v(IDLE), Some(100.0)), t0);
    assert_eq!(s.to_status().progress, Some(1.0));
    // Next job: OctoPrint's first "printing" message still says 100 %.
    s.apply_current(
        &current(v(PRINTING), Some(100.0)),
        t0 + Duration::from_secs(5),
    );
    assert_eq!(s.to_status().progress, None);
    s.apply_current(
        &current(v(PRINTING), Some(3.0)),
        t0 + Duration::from_secs(6),
    );
    assert_eq!(s.to_status().progress, Some(0.03));
    // Later 100 % is real.
    s.apply_current(
        &current(v(PRINTING), Some(100.0)),
        t0 + Duration::from_secs(60),
    );
    assert_eq!(s.to_status().progress, Some(1.0));
}

#[test]
fn no_end_event_is_guessed_after_the_grace() {
    let t0 = Instant::now();
    let mut s = OctoState::default();
    s.apply_current(&current(v(PRINTING), Some(55.0)), t0);
    s.apply_current(&current(v(IDLE), Some(55.0)), t0 + Duration::from_secs(1));
    s.settle(t0 + Duration::from_secs(5));
    assert_eq!(s.to_status().state, PrinterState::Printing);
    s.settle(t0 + Duration::from_secs(1) + END_GRACE);
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Idle);
    assert_eq!(st.print_end, Some(PrintEnd::Cancelled));
    assert!(st.print_end_guessed);
}

#[test]
fn lost_connection_keeps_the_print_unconfirmed() {
    let t0 = Instant::now();
    let mut s = OctoState::default();
    s.apply_current(&current(v(PRINTING), Some(30.0)), t0);
    s.lost();
    assert_eq!(s.to_status().state, PrinterState::Offline);
    // Back, idle, no event ever comes: the end is a guess.
    s.apply_current(&current(v(IDLE), Some(30.0)), t0 + Duration::from_secs(60));
    assert_eq!(s.to_status().state, PrinterState::Printing);
    s.settle(t0 + Duration::from_secs(60) + END_GRACE);
    assert!(s.to_status().print_end_guessed);
}

#[test]
fn profile_gives_bed_and_nozzle() {
    let profiles = json!({"profiles": {
        "_default": {"id": "_default", "name": "Default", "model": "Generic RepRap Printer", "default": true,
            "volume": {"width": 200.0, "depth": 200.0, "height": 200.0},
            "extruder": {"count": 1, "nozzleDiameter": 0.4}, "heatedBed": true},
        "big": {"id": "big", "name": "Big", "model": "", "default": false,
            "volume": {"width": 300.0, "depth": 250.0, "height": 300.0},
            "extruder": {"count": 2, "nozzleDiameter": 0.6}}
    }});
    let mut caps = PrinterCapabilities::default();
    apply_profile(&mut caps, active_profile(&profiles, None).expect("default"));
    assert_eq!(caps.bed_size, Some((200.0, 200.0)));
    assert_eq!((caps.extruder_count, caps.nozzle_diameter), (1, Some(0.4)));
    assert_eq!(
        caps.printer_model.as_deref(),
        Some("Generic RepRap Printer")
    );
    let mut caps = PrinterCapabilities::default();
    apply_profile(
        &mut caps,
        active_profile(&profiles, Some("big")).expect("big"),
    );
    assert_eq!(caps.bed_size, Some((300.0, 250.0)));
    assert_eq!((caps.extruder_count, caps.nozzle_diameter), (2, Some(0.6)));
    assert_eq!(caps.printer_model.as_deref(), Some("Big"));
}

fn installed(keys: &[(&str, bool)]) -> Value {
    json!({"plugins": keys.iter().map(|(k, e)| json!({"key": k, "enabled": e})).collect::<Vec<_>>()})
}

#[test]
fn plugin_detection() {
    // None.
    let none = spool_plugins(Some(&installed(&[("virtual_printer", true)])), &json!({}));
    assert!(none.is_empty());

    // OctoPrint-Spoolman with its URL and selection.
    let settings = json!({"Spoolman": {"spoolmanUrl": "http://10.0.0.10:7912",
        "selectedSpoolIds": {"0": {"spoolId": "4"}, "1": {"spoolId": 9}, "2": {"spoolId": null}}}});
    let p = spool_plugins(Some(&installed(&[("Spoolman", true)])), &settings);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].kind, HostSpoolPluginKind::Spoolman);
    assert_eq!(p[0].url.as_deref(), Some("http://10.0.0.10:7912"));
    assert_eq!(
        p[0].selected,
        [
            ToolSpool {
                tool: 0,
                spool_id: 4
            },
            ToolSpool {
                tool: 1,
                spool_id: 9
            }
        ]
    );

    // Disabled in the plugin manager: not there.
    assert!(spool_plugins(Some(&installed(&[("Spoolman", false)])), &settings).is_empty());

    // Old inventory plugins.
    let p = spool_plugins(
        Some(&installed(&[
            ("SpoolManager", true),
            ("filamentmanager", true),
        ])),
        &json!({}),
    );
    let kinds: Vec<_> = p.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            HostSpoolPluginKind::SpoolManager,
            HostSpoolPluginKind::FilamentManager
        ]
    );

    // No plugin manager access: settings presence decides.
    assert_eq!(spool_plugins(None, &settings).len(), 1);
}

#[test]
fn webcams_need_a_configured_address() {
    let base = "http://10.0.0.11:8082";
    let cams = configured_webcams(
        &json!({"webcamEnabled": true, "webcams": [{"name": "classic", "displayName": "Classic Webcam",
            "canSnapshot": true,
            "compat": {"snapshot": "http://localhost:8080/?action=snapshot", "stream": "/webcam/?action=stream"}}]}),
        base,
    );
    assert_eq!(cams.len(), 1);
    assert_eq!(
        cams[0].snapshot_url.as_deref(),
        Some("http://10.0.0.11:8080/?action=snapshot")
    );
    assert_eq!(
        cams[0].stream_url.as_deref(),
        Some("http://10.0.0.11:8082/webcam/?action=stream")
    );
    assert!(configured_webcams(
        &json!({"webcamEnabled": false, "webcams": [{"compat": {"snapshot": "x"}}]}),
        base
    )
    .is_empty());
    assert!(configured_webcams(&json!({"webcams": []}), base).is_empty());
}

#[test]
fn capability_set_is_what_the_api_offers() {
    use PrinterCommand as C;
    let supported = [
        C::Pause,
        C::Resume,
        C::Cancel,
        C::SetNozzleTemp { target: 200.0 },
        C::SetBedTemp { target: 60.0 },
        C::Home { axes: vec![] },
        C::Jog {
            x: Some(10.0),
            y: None,
            z: None,
            speed: None,
        },
        C::Extrude {
            length: 5.0,
            speed: 300.0,
        },
        C::MotorsOff,
        C::Gcode {
            command: "G28\nM105".into(),
        },
        C::EmergencyStop,
    ];
    for c in &supported {
        assert!(command_request(c).is_some(), "{c:?}");
    }
    for c in [
        C::BabyStep { offset: 0.05 },
        C::SetLight {
            brightness: 1.0,
            node: None,
            color: None,
        },
        C::Macro {
            name: "PURGE".into(),
        },
    ] {
        assert!(command_request(&c).is_none(), "{c:?}");
    }
    let (path, body) = command_request(&C::Jog {
        x: Some(10.0),
        y: None,
        z: Some(-1.0),
        speed: Some(3000.0),
    })
    .expect("jog");
    assert_eq!(path, "/api/printer/printhead");
    assert_eq!(
        body,
        json!({"command": "jog", "absolute": false, "x": 10.0, "z": -1.0, "speed": 3000.0})
    );
    let (_, body) = command_request(&C::Gcode {
        command: "G28\n\n M105 ".into(),
    })
    .expect("gcode");
    assert_eq!(body, json!({"commands": ["G28", "M105"]}));
    let (_, body) = command_request(&C::Home {
        axes: vec!["X".into()],
    })
    .expect("home");
    assert_eq!(body, json!({"command": "home", "axes": ["x"]}));
}

// ---------------------------------------------------------------------------
// Reconnect against a fake OctoPrint
// ---------------------------------------------------------------------------

mod fake {
    use std::sync::Arc;

    use axum::{
        extract::{ws::Message, State, WebSocketUpgrade},
        response::IntoResponse,
        routing::{get, post},
        Json, Router,
    };

    use super::*;

    #[derive(Default)]
    pub struct Fake {
        pub sockets: AtomicUsize,
        pub authed: AtomicUsize,
    }

    async fn ws(ws: WebSocketUpgrade, State(f): State<Arc<Fake>>) -> impl IntoResponse {
        ws.on_upgrade(move |mut s| async move {
            let n = f.sockets.fetch_add(1, Ordering::SeqCst);
            // First message must be the auth.
            if let Some(Ok(Message::Text(t))) = s.recv().await {
                if t.as_str().contains("\"auth\":\"foreman:s1\"") {
                    f.authed.fetch_add(1, Ordering::SeqCst);
                }
            }
            let msg = json!({"current": current(v(PRINTING), Some(10.0 + n as f64))}).to_string();
            let _ = s.send(Message::Text(msg.into())).await;
            if n == 0 {
                // OctoPrint restarts: the socket drops.
                return;
            }
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let msg = json!({"current": current(v(PRINTING), Some(50.0))}).to_string();
                if s.send(Message::Text(msg.into())).await.is_err() {
                    return;
                }
            }
        })
    }

    pub async fn serve() -> (String, Arc<Fake>) {
        let fake = Arc::new(Fake::default());
        let app = Router::new()
            .route("/api/login", post(|| async { Json(json!({"name": "foreman", "session": "s1"})) }))
            .route("/api/version", get(|| async { Json(json!({"text": "OctoPrint 2.0.2"})) }))
            .route("/api/connection", get(|| async { Json(json!({"current": {"printerProfile": "_default"}})) }))
            .route("/api/printerprofiles", get(|| async {
                Json(json!({"profiles": {"_default": {"default": true, "name": "Default",
                    "volume": {"width": 220.0, "depth": 220.0}, "extruder": {"count": 1, "nozzleDiameter": 0.4}}}}))
            }))
            .route("/api/settings", get(|| async { Json(json!({"plugins": {}, "webcam": {"webcamEnabled": false}})) }))
            .route("/plugin/pluginmanager/plugins", get(|| async { Json(json!({"plugins": []})) }))
            .route("/sockjs/websocket", get(ws))
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), fake)
    }
}

#[tokio::test]
async fn reconnects_and_resyncs_after_octoprint_restarts() {
    let (url, fake) = fake::serve().await;
    let (tx, mut rx) = broadcast::channel(256);
    let driver = OctoPrintDriver::new(
        OctoPrintConfig {
            printer_id: 7,
            url,
            api_key: Some("k".into()),
        },
        Arc::new(tx),
    );
    let caps = driver.connect().await.expect("connect");
    assert_eq!(caps.bed_size, Some((220.0, 220.0)));
    assert!(caps.webcams.is_empty(), "no camera configured");

    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Ok(ServerEvent::PrinterStatus { status, .. })) => {
                seen.push((status.state.clone(), status.progress));
                if status.progress == Some(0.5) {
                    break;
                }
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    driver.disconnect().await.expect("disconnect");
    let states: Vec<_> = seen.iter().map(|(s, _)| s.clone()).collect();
    let first_print = states
        .iter()
        .position(|s| *s == PrinterState::Printing)
        .expect("printing");
    let offline = states[first_print..]
        .iter()
        .position(|s| *s == PrinterState::Offline)
        .expect("offline after the drop");
    assert!(
        states[first_print + offline..].contains(&PrinterState::Printing),
        "back to printing after reconnect: {seen:?}"
    );
    assert_eq!(
        seen.last().and_then(|(_, p)| *p),
        Some(0.5),
        "re-synced: {seen:?}"
    );
    assert!(fake.sockets.load(Ordering::SeqCst) >= 2);
    assert_eq!(
        fake.authed.load(Ordering::SeqCst),
        fake.sockets.load(Ordering::SeqCst),
        "every socket authenticated"
    );
}
