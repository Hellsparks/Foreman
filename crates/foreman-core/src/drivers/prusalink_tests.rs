use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;
use crate::drivers::prusalink_http::{authorization, parse_challenge, Challenge};

// ---------------------------------------------------------------------------
// Digest
// ---------------------------------------------------------------------------

#[test]
fn digest_rfc2617_example() {
    // RFC 2617 §3.5.
    let ch = parse_challenge(
        "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", \
         nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"",
    )
    .expect("challenge");
    assert!(ch.qop_auth);
    let h = authorization(
        &ch,
        "Mufasa",
        "Circle Of Life",
        "GET",
        "/dir/index.html",
        1,
        "0a4f113b",
    );
    assert!(
        h.contains("response=\"6629fae49393a05397450978507c4ef1\""),
        "{h}"
    );
    assert!(h.contains("nc=00000001"), "{h}");
    assert!(
        h.contains("opaque=\"5ccc069c403ebaf9f0171e9517f40e41\""),
        "{h}"
    );
}

#[test]
fn digest_without_qop_as_prusa_firmware_sends() {
    let ch =
        parse_challenge("Digest realm=\"Printer API\", nonce=\"4e020ac400000d53\", stale=false")
            .expect("challenge");
    assert_eq!(
        ch,
        Challenge {
            realm: "Printer API".into(),
            nonce: "4e020ac400000d53".into(),
            opaque: None,
            qop_auth: false,
            stale: false,
        }
    );
    let h = authorization(&ch, "maker", "secret", "GET", "/api/v1/status", 1, "x");
    // RFC 2069: MD5(HA1:nonce:HA2).
    let ha1 = format!("{:x}", md5::compute("maker:Printer API:secret"));
    let ha2 = format!("{:x}", md5::compute("GET:/api/v1/status"));
    let want = format!(
        "{:x}",
        md5::compute(format!("{ha1}:4e020ac400000d53:{ha2}"))
    );
    assert!(h.contains(&format!("response=\"{want}\"")), "{h}");
    assert!(!h.contains("qop"), "{h}");
}

#[test]
fn challenge_parsing_edges() {
    assert!(parse_challenge("Basic realm=\"x\"").is_none());
    assert!(parse_challenge("Digest realm=\"x\"").is_none(), "no nonce");
    assert!(
        parse_challenge("Digest realm=\"x\", nonce=\"n\", algorithm=SHA-256").is_none(),
        "only MD5 is spoken"
    );
    let ch = parse_challenge("digest realm=\"a, b\", nonce=n1, stale=TRUE").expect("ch");
    assert_eq!(
        (ch.realm.as_str(), ch.nonce.as_str(), ch.stale),
        ("a, b", "n1", true)
    );
}

#[test]
fn auth_from_printer_fields() {
    assert_eq!(
        PrusaAuth::from_fields(None, Some("pw"), None),
        PrusaAuth::Digest {
            user: "maker".into(),
            password: "pw".into()
        }
    );
    assert_eq!(
        PrusaAuth::from_fields(Some(" me "), Some("pw"), Some("key")),
        PrusaAuth::Digest {
            user: "me".into(),
            password: "pw".into()
        }
    );
    assert_eq!(
        PrusaAuth::from_fields(Some("maker"), Some("  "), Some("k1")),
        PrusaAuth::ApiKey("k1".into())
    );
    assert_eq!(PrusaAuth::from_fields(None, None, None), PrusaAuth::None);
}

/// A PrusaLink stand-in: Digest without qop, a nonce that changes every
/// `rotate` requests (answered `401 stale=true`, as a restarted printer would).
async fn digest_server(rotate: u32) -> (String, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let served = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&served);
    tokio::spawn(async move {
        let mut n = 0u32;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 16 << 10];
            let mut got = 0;
            while let Ok(k) = sock.read(&mut buf[got..]).await {
                got += k;
                if k == 0 || buf[..got].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req = String::from_utf8_lossy(&buf[..got]).to_string();
            let line = req.lines().next().unwrap_or("").to_owned();
            let mut parts = line.split(' ');
            let method = parts.next().unwrap_or("").to_owned();
            let uri = parts.next().unwrap_or("").to_owned();
            let nonce = format!("nonce{}", n / rotate);
            n += 1;
            let auth = req
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                .map(|l| l["authorization:".len()..].trim().to_owned());
            let ok = auth.as_deref().is_some_and(|a| {
                let ha1 = format!("{:x}", md5::compute("maker:Printer API:pw"));
                let ha2 = format!("{:x}", md5::compute(format!("{method}:{uri}")));
                let want = format!("{:x}", md5::compute(format!("{ha1}:{nonce}:{ha2}")));
                a.contains(&format!("nonce=\"{nonce}\""))
                    && a.contains(&format!("response=\"{want}\""))
            });
            let resp = if ok {
                count.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"printer":{"state":"IDLE"}}"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            } else {
                let stale = auth.is_some();
                format!(
                    "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Digest realm=\"Printer API\", nonce=\"{nonce}\", stale={stale}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
            };
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), served)
}

#[tokio::test]
async fn digest_login_answers_the_challenge_and_survives_a_new_nonce() {
    let (url, served) = digest_server(3).await;
    let http = PrusaHttp::new(
        &url,
        PrusaAuth::Digest {
            user: "maker".into(),
            password: "pw".into(),
        },
    );
    for i in 0..6 {
        let v = http
            .get_json("/api/v1/status")
            .await
            .unwrap_or_else(|e| panic!("request {i}: {e}"))
            .expect("body");
        assert_eq!(v.pointer("/printer/state"), Some(&json!("IDLE")));
    }
    assert_eq!(served.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn wrong_password_is_a_login_error() {
    let (url, _) = digest_server(1000).await;
    let http = PrusaHttp::new(
        &url,
        PrusaAuth::Digest {
            user: "maker".into(),
            password: "nope".into(),
        },
    );
    let e = http.get_json("/api/v1/status").await.expect_err("refused");
    assert!(e.to_string().contains("refused the login"), "{e}");
}

// ---------------------------------------------------------------------------
// Status mapping
// ---------------------------------------------------------------------------

#[test]
fn state_mapping() {
    use PrinterState::*;
    let cases = [
        ("IDLE", false, Idle),
        ("READY", false, Idle),
        ("BUSY", false, Idle),
        ("BUSY", true, Printing),
        ("PRINTING", true, Printing),
        ("PAUSED", true, Paused),
        ("ATTENTION", true, Paused),
        ("ATTENTION", false, Idle),
        ("FINISHED", true, Idle),
        ("STOPPED", true, Idle),
        ("ERROR", false, Error),
        ("printing", true, Printing),
        ("SOMETHING_NEW", false, Offline),
    ];
    for (s, job, want) in cases {
        assert_eq!(map_state(s, job), want, "{s} job={job}");
    }
    assert_eq!(reported_end("FINISHED"), Some(PrintEnd::Complete));
    assert_eq!(reported_end("STOPPED"), Some(PrintEnd::Cancelled));
    assert_eq!(reported_end("ERROR"), Some(PrintEnd::Error));
    assert_eq!(reported_end("IDLE"), None);
}

fn status(state: &str, job: Option<(i64, f64)>) -> Value {
    let mut v = json!({"printer": {"state": state, "temp_nozzle": 215.2, "target_nozzle": 215.0,
        "temp_bed": 60.1, "target_bed": 60.0}});
    if let Some((id, p)) = job {
        v["job"] = json!({"id": id, "progress": p, "time_printing": 30, "time_remaining": 90});
    }
    v
}

fn job_answer(id: i64) -> Value {
    json!({"id": id, "state": "PRINTING", "progress": 10.0, "time_printing": 30,
        "file": {"name": "FOREMA~1.GCO", "display_name": "Foreman_mk4_tiny.gcode",
            "path": "/usb", "display_path": "/usb/Foreman_mk4_tiny.gcode",
            "meta": {"filament used [mm]": 48.0, "estimated_print_time": 60}}})
}

#[test]
fn a_print_from_start_to_finished() {
    let mut s = PrusaState::default();
    assert_eq!(
        s.to_status().state,
        PrinterState::Offline,
        "before the first poll"
    );
    s.apply_status(&status("IDLE", None));
    assert_eq!(s.to_status().state, PrinterState::Idle);
    s.apply_status(&status("PRINTING", Some((7, 10.0))));
    assert!(s.needs_job());
    s.apply_job(&job_answer(7));
    assert!(!s.needs_job());
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Printing);
    assert_eq!(st.filename.as_deref(), Some("Foreman_mk4_tiny.gcode"));
    assert_eq!(st.progress, Some(0.1));
    assert_eq!(st.tool_estimates_mm, vec![48.0]);
    assert_eq!(st.remaining_time, Some(90));
    assert_eq!(st.nozzle.map(|t| t.target), Some(215.0));
    assert_eq!(st.print_end, None);
    s.apply_status(&status("PAUSED", Some((7, 40.0))));
    assert_eq!(s.to_status().state, PrinterState::Paused);
    s.apply_status(&status("PRINTING", Some((7, 99.0))));
    s.apply_status(&status("FINISHED", Some((7, 100.0))));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Idle);
    assert_eq!(st.print_end, Some(PrintEnd::Complete));
    assert!(!st.print_end_guessed);
    // The user clears the screen: the end stays until the next print.
    s.apply_status(&status("IDLE", None));
    assert_eq!(s.to_status().print_end, Some(PrintEnd::Complete));
    // The next print clears it and reads the new job's file.
    s.apply_status(&status("PRINTING", Some((8, 0.0))));
    let st = s.to_status();
    assert_eq!(st.print_end, None);
    assert_eq!(st.filename, None, "job 8's file not read yet");
    assert!(st.tool_estimates_mm.is_empty());
    assert!(s.needs_job());
}

#[test]
fn stopped_is_a_confirmed_cancel_with_its_progress() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((3, 42.0))));
    s.apply_status(&status("STOPPED", Some((3, 42.0))));
    let st = s.to_status();
    assert_eq!(
        (st.state, st.print_end),
        (PrinterState::Idle, Some(PrintEnd::Cancelled))
    );
    assert!(!st.print_end_guessed);
    assert_eq!(st.progress, Some(0.42));
}

#[test]
fn attention_during_a_print_is_a_pause_with_the_printers_message() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((3, 20.0))));
    let mut v = status("ATTENTION", Some((3, 20.0)));
    v["printer"]["status_printer"] = json!({"ok": false, "message": "Filament runout"});
    s.apply_status(&v);
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Paused);
    assert_eq!(st.display_message.as_deref(), Some("Filament runout"));
    assert_eq!(st.print_end, None);
    assert!(st.waiting_at_printer);
    // Answered on the screen: printing again, no longer waiting.
    s.apply_status(&status("PRINTING", Some((3, 21.0))));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Printing);
    assert!(!st.waiting_at_printer);
}

/// MK4-emu at print start: ATTENTION with the job PAUSED at 0 %, no message.
#[test]
fn attention_at_print_start_waits_at_the_printer() {
    let mut s = PrusaState::default();
    s.apply_status(&status("ATTENTION", Some((1, 0.0))));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Paused);
    assert!(st.waiting_at_printer);
    assert_eq!(
        st.display_message.as_deref(),
        Some("Waiting for an answer on the printer's screen")
    );
    // Without a job: idle and waiting, not an error.
    let mut s = PrusaState::default();
    s.apply_status(&status("ATTENTION", None));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Idle);
    assert!(st.waiting_at_printer);
    // Offline: not known to be waiting.
    s.lost();
    assert!(!s.to_status().waiting_at_printer);
}

#[test]
fn reconnect_after_a_restart_mid_print_ends_as_a_guess() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((5, 60.0))));
    s.lost();
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Offline);
    assert_eq!(st.print_end, None, "offline is not an end");
    // Back after a reboot: idle, the print is gone.
    s.apply_status(&status("IDLE", None));
    let st = s.to_status();
    assert_eq!(
        (st.state, st.print_end),
        (PrinterState::Idle, Some(PrintEnd::Cancelled))
    );
    assert!(st.print_end_guessed, "no FINISHED/STOPPED was seen");
}

#[test]
fn reconnect_mid_print_resyncs_to_the_same_job() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((5, 60.0))));
    s.apply_job(&job_answer(5));
    s.lost();
    s.apply_status(&status("PRINTING", Some((5, 65.0))));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Printing);
    assert_eq!(st.print_end, None);
    assert_eq!(st.filename.as_deref(), Some("Foreman_mk4_tiny.gcode"));
    assert!(!s.needs_job(), "same job: no re-read");
}

#[test]
fn reconnect_to_a_finished_print_is_confirmed() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((5, 98.0))));
    s.lost();
    s.apply_status(&status("FINISHED", Some((5, 100.0))));
    let st = s.to_status();
    assert_eq!(st.print_end, Some(PrintEnd::Complete));
    assert!(!st.print_end_guessed);
}

#[test]
fn a_stale_job_answer_is_ignored() {
    let mut s = PrusaState::default();
    s.apply_status(&status("PRINTING", Some((9, 1.0))));
    s.apply_job(&job_answer(8));
    assert_eq!(s.filename, None);
    assert!(s.needs_job());
}

#[test]
fn job_files_and_estimates() {
    let f = |file: Value| job_file(&json!({ "file": file }));
    assert_eq!(
        f(json!({"display_path": "/usb/parts/Cube.bgcode", "name": "CUBE~1.BGC"})).as_deref(),
        Some("parts/Cube.bgcode")
    );
    assert_eq!(
        f(json!({"path": "/usb/parts", "name": "CUBE~1.BGC", "display_name": "Cube.bgcode"}))
            .as_deref(),
        Some("parts/Cube.bgcode")
    );
    assert_eq!(
        f(json!({"path": "/usb/CUBE~1.BGC", "name": "CUBE~1.BGC", "display_name": "Cube.bgcode"}))
            .as_deref(),
        Some("Cube.bgcode")
    );
    assert_eq!(f(json!({})), None);
    assert_eq!(
        tool_estimates(
            &json!({"filament used [mm] per tool": [100.5, 0.0, 20.0], "filament used [mm]": 120.5})
        ),
        vec![100.5, 0.0, 20.0]
    );
    assert_eq!(
        tool_estimates(&json!({"filament used [mm]": "812.3"})),
        vec![812.3]
    );
    assert!(tool_estimates(&json!({"filament used [mm]": 0})).is_empty());
}

// ---------------------------------------------------------------------------
// Capabilities
// ---------------------------------------------------------------------------

#[test]
fn caps_of_the_mk4_emulator() {
    // As MK4-emu (firmware 6.6.0) answers.
    let version = json!({"api": "2.0.0", "server": "2.1.2", "nozzle_diameter": 0.40, "text": "PrusaLink",
        "hostname": "prusa-mk4", "firmware": "6.6.0+15528.LOCAL", "printer": "1.4.0",
        "capabilities": {"upload-by-put": true}});
    let info = json!({"nozzle_diameter": 0.40, "mmu": false, "serial": "4558-27000019005259999",
        "hostname": "prusa-mk4", "min_extrusion_temp": 170});
    let c = caps_from(&version, &info, None);
    assert_eq!(c.printer_model.as_deref(), Some("MK4"));
    assert_eq!(c.bed_size, Some((250.0, 210.0)));
    assert_eq!(c.nozzle_diameter, Some(0.4));
    assert_eq!(c.extruder_count, 1);
    assert_eq!(c.enclosed, Some(false));
    assert_eq!(c.firmware_version.as_deref(), Some("6.6.0+15528.LOCAL"));
    assert_eq!(c.hostname.as_deref(), Some("prusa-mk4"));
    assert!(c.webcams.is_empty(), "no camera over PrusaLink");
    assert!(c.macros.is_empty());
}

#[test]
fn models_and_slots() {
    assert_eq!(
        model_facts("2.1.0").map(|m| (m.name, m.bed)),
        Some(("MINI", Some((180.0, 180.0))))
    );
    assert_eq!(model_facts("3.1.0").map(|m| m.name), Some("XL"));
    assert_eq!(
        model_facts("7.1.0").map(|m| (m.name, m.enclosed)),
        Some(("CORE One", Some(true)))
    );
    assert_eq!(model_facts("1.3.9").map(|m| m.name), Some("MK3.9"));
    assert_eq!(model_facts("99.0.0"), None);
    // MMU3: five filament slots on one nozzle.
    assert_eq!(slot_count(&json!({"mmu": true}), None), 5);
    // Slots the status lists (XL tools) win.
    let st = json!({"printer": {"slot": {"active": 1, "slots": {"1": {}, "2": {}}}}});
    assert_eq!(slot_count(&json!({"mmu": false}), Some(&st)), 2);
    assert_eq!(slot_count(&json!({}), None), 1);
}

#[test]
fn commands_prusalink_can_and_cannot_do() {
    let (m, p) = command_request(&PrinterCommand::Pause, Some(12))
        .expect("pause")
        .expect("job");
    assert_eq!(
        (m, p.as_str()),
        (reqwest::Method::PUT, "/api/v1/job/12/pause")
    );
    let (m, p) = command_request(&PrinterCommand::Resume, Some(12))
        .expect("resume")
        .expect("job");
    assert_eq!(
        (m, p.as_str()),
        (reqwest::Method::PUT, "/api/v1/job/12/resume")
    );
    let (m, p) = command_request(&PrinterCommand::Cancel, Some(12))
        .expect("cancel")
        .expect("job");
    assert_eq!((m, p.as_str()), (reqwest::Method::DELETE, "/api/v1/job/12"));
    assert!(matches!(
        command_request(&PrinterCommand::Cancel, None),
        Some(Err(_))
    ));
    for cmd in [
        PrinterCommand::Gcode {
            command: "G28".into(),
        },
        PrinterCommand::Home { axes: vec![] },
        PrinterCommand::SetNozzleTemp { target: 200.0 },
        PrinterCommand::MotorsOff,
        PrinterCommand::EmergencyStop,
    ] {
        assert!(command_request(&cmd, Some(1)).is_none(), "{cmd:?}");
    }
}

#[test]
fn file_paths() {
    use crate::drivers::prusalink_files::{entry_of, files_path, storage_relative};
    assert_eq!(files_path("", true).expect("root"), "/api/v1/files/usb/");
    assert_eq!(
        files_path("a b/Cube #1.bgcode", false).expect("file"),
        "/api/v1/files/usb/a%20b/Cube%20%231.bgcode"
    );
    assert!(files_path("../x", false).is_err());
    assert_eq!(storage_relative("/usb/a/b.gcode"), "a/b.gcode");
    assert_eq!(storage_relative("/usbstick/b.gcode"), "usbstick/b.gcode");
    let e = entry_of(
        "parts",
        &json!({"name": "CUBE~1.BGC", "display_name": "Cube.bgcode", "type": "PRINT_FILE",
            "size": 2048, "m_timestamp": 1700000000, "meta": {"estimated_print_time": 600}}),
    )
    .expect("entry");
    assert_eq!(
        (e.path.as_str(), e.size, e.is_dir),
        ("parts/Cube.bgcode", 2048, false)
    );
    assert_eq!(e.meta.and_then(|m| m.estimated_time), Some(600.0));
    let d = entry_of(
        "",
        &json!({"name": "PARTS", "display_name": "parts", "type": "FOLDER"}),
    )
    .expect("dir");
    assert!(d.is_dir);
}

#[test]
fn prints_start_by_the_stored_8_3_path() {
    use crate::drivers::prusalink_files::stored_path;
    // MK4-emu's answer (201) to PUT /api/v1/files/usb/Foreman%20probe%20long%20name.gcode.
    let put = json!({"name": "FOREMA~1.GCO", "ro": false, "type": "PRINT_FILE",
        "m_timestamp": 2680059848u64, "size": 1035,
        "refs": {"icon": "/thumb/s/usb/FOREMA~1.GCO", "thumbnail": "/thumb/l/usb/FOREMA~1.GCO",
            "download": "/usb/FOREMA~1.GCO"},
        "display_name": "Foreman probe long name.gcode"});
    assert_eq!(
        stored_path("Foreman probe long name.gcode", &put).as_deref(),
        Some("FOREMA~1.GCO")
    );
    // In a folder: the download ref carries the folder's own 8.3 name.
    let nested = json!({"name": "CUBE~1.BGC", "refs": {"download": "/usb/PARTS~1/CUBE~1.BGC"}});
    assert_eq!(
        stored_path("My parts/Cube.bgcode", &nested).as_deref(),
        Some("PARTS~1/CUBE~1.BGC")
    );
    // No refs: the 8.3 name in the folder it was sent to.
    let bare = json!({"name": "CUBE~1.BGC"});
    assert_eq!(
        stored_path("parts/Cube.bgcode", &bare).as_deref(),
        Some("parts/CUBE~1.BGC")
    );
    assert_eq!(stored_path("Cube.bgcode", &json!({})), None);
    // The listing still shows and addresses it by the long name.
    let e = crate::drivers::prusalink_files::entry_of("", &put).expect("entry");
    assert_eq!(
        (e.name.as_str(), e.path.as_str()),
        (
            "Foreman probe long name.gcode",
            "Foreman probe long name.gcode"
        )
    );
}

// ---------------------------------------------------------------------------
// Foreman Connect overlay
// ---------------------------------------------------------------------------

#[test]
fn connect_view_lays_temps_and_dialog_over_the_poll() {
    let mut s = PrusaState::default();
    s.apply_status(
        &json!({"printer": {"state": "ATTENTION", "temp_nozzle": 20.0, "target_nozzle": 0.0}}),
    );
    let mut view = ConnectView::default();
    view.apply(&json!({
        "tools": {"0": {"active": true, "nozzle_temp": 214.6, "nozzle_target_temp": 215}},
        "temp_bed": 59.9, "target_bed": 60.0,
        "data": {"title": "Filament runout", "text": "Load filament", "buttons": ["Continue"]},
        "dialog_id": 4, "state": "ATTENTION", "event": "STATE_CHANGED"
    }));
    // The pushed temperatures came after the poll's.
    let st = with_connect(s.to_status(), &view, s.temps_at);
    assert_eq!(
        st.nozzle.as_ref().map(|t| (t.actual, t.target)),
        Some((214.6, 215.0))
    );
    assert_eq!(st.bed.as_ref().map(|t| t.target), Some(60.0));
    assert_eq!(
        st.display_message.as_deref(),
        Some("Filament runout: Load filament")
    );
    assert!(st.waiting_at_printer);
    assert_eq!(
        st.dialog.as_ref().map(|d| (d.id, d.buttons.clone())),
        Some((4, vec!["Continue".to_owned()]))
    );
    // Offline over PrusaLink: nothing is laid over it.
    let st = with_connect(PrusaState::default().to_status(), &view, None);
    assert_eq!(st.state, PrinterState::Offline);
    assert!(st.dialog.is_none());
}

/// MK4-emu, 2026-12-06: bed target 35 then 0. The printer's last full telemetry
/// still said 35 a minute later; PrusaLink's poll said 0. The newer reading wins.
#[test]
fn connect_temps_older_than_the_poll_do_not_hide_it() {
    let mut view = ConnectView::default();
    view.apply(&json!({"temp_bed": 19.3, "target_bed": 35.0, "state": "IDLE"}));
    let mut s = PrusaState::default();
    s.apply_status(&json!({"printer": {"state": "IDLE", "temp_bed": 19.3, "target_bed": 0.0}}));
    let st = with_connect(s.to_status(), &view, s.temps_at);
    assert_eq!(st.bed.as_ref().map(|t| t.target), Some(0.0));
    // Telemetry after that poll wins again (target set to 0 over Connect too).
    view.apply(&json!({"temp_bed": 20.0, "target_bed": 0.0, "state": "IDLE"}));
    let st = with_connect(s.to_status(), &view, s.temps_at);
    assert_eq!(
        st.bed.as_ref().map(|t| (t.actual, t.target)),
        Some((20.0, 0.0))
    );
}

#[test]
fn connect_target_only_update_keeps_the_last_actual() {
    let mut view = ConnectView::default();
    // A target before any reading: actual unknown, nothing to show yet.
    view.apply(&json!({"target_bed": 35.0, "state": "IDLE"}));
    assert!(view.bed.is_none());
    view.apply(&json!({"temp_bed": 19.3, "target_bed": 35.0, "state": "IDLE"}));
    let first = view.temps_at;
    // Target only, set to 0: the target changes, the last actual stays.
    view.apply(&json!({"target_bed": 0.0, "state": "IDLE"}));
    assert_eq!(
        view.bed.as_ref().map(|t| (t.actual, t.target)),
        Some((19.3, 0.0))
    );
    assert!(view.temps_at >= first);
    // Temperature only: the last target stays.
    view.apply(&json!({"temp_bed": 21.0, "state": "IDLE"}));
    assert_eq!(
        view.bed.as_ref().map(|t| (t.actual, t.target)),
        Some((21.0, 0.0))
    );
    // Nozzle from the top-level fields (MK4 websocket telemetry), target 0 kept as 0.
    view.apply(&json!({"temp_nozzle": 19.0, "target_nozzle": 0.0, "state": "IDLE"}));
    assert_eq!(
        view.nozzle.as_ref().map(|t| (t.actual, t.target)),
        Some((19.0, 0.0))
    );
    // A message without temperatures changes nothing.
    let at = view.temps_at;
    view.apply(&json!({"state": "IDLE"}));
    assert_eq!(view.temps_at, at);
    assert_eq!(view.bed.as_ref().map(|t| t.target), Some(0.0));
}

/// Legacy `/api/printer` on MK4-emu: `telemetry.material` is `---` with nothing loaded.
#[test]
fn printer_reported_material_from_the_legacy_api() {
    let mut s = PrusaState::default();
    s.apply_status(&json!({"printer": {"state": "IDLE"}}));
    assert_eq!(s.to_status().printer_material, None);
    s.apply_printer(&json!({"telemetry": {"material": "---", "temp-bed": 19.3}}));
    assert_eq!(s.to_status().printer_material.as_deref(), Some(""));
    s.apply_printer(&json!({"telemetry": {"material": "PETG"}}));
    assert_eq!(s.to_status().printer_material.as_deref(), Some("PETG"));
    // An answer without the field keeps what was known.
    s.apply_printer(&json!({"telemetry": {}}));
    assert_eq!(s.to_status().printer_material.as_deref(), Some("PETG"));
}
