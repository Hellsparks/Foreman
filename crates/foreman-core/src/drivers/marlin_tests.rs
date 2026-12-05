//! Marlin driver tests against a mock Marlin: line numbers and checksums checked
//! like the firmware does, with injected checksum errors, lost `ok`s, busy
//! keepalives and a connection dropped mid-stream.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::broadcast,
};

use super::*;
use crate::drivers::{marlin_link, marlin_proto::checksum};

// ---------------------------------------------------------------------------
// Mock Marlin
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MockCfg {
    /// Line numbers answered with a checksum error the first time they arrive.
    corrupt: HashSet<u64>,
    /// Line numbers swallowed without an answer the first time they arrive.
    lose: HashSet<u64>,
    /// Busy keepalives (100 ms apart) before G28's ok.
    busy_lines: usize,
    /// Close the connection after this many G1 lines on it (once).
    drop_after_g1: Option<usize>,
    /// Pause before every G1's ok (lets tests pause/cancel mid-stream).
    g1_delay_ms: u64,
    /// Report Cap:SDCARD and a card with files.
    sd: bool,
}

#[derive(Default)]
struct Mock {
    cfg: StdMutex<MockCfg>,
    /// Commands executed, in order; "#connect" at each new connection.
    log: StdMutex<Vec<String>>,
}

impl Mock {
    fn cfg(&self) -> std::sync::MutexGuard<'_, MockCfg> {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn push(&self, s: &str) {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(s.to_owned());
    }
    /// Executed commands of one kind (by first word).
    fn executed(&self, word: &str) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|c| c.split_whitespace().next() == Some(word))
            .collect()
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(s: S, m: Arc<Mock>) {
    m.push("#connect");
    let (r, mut w) = tokio::io::split(s);
    let mut lines = BufReader::new(r).lines();
    let mut last: u64 = 0;
    let mut g1s = 0usize;
    while let Ok(Some(raw)) = lines.next_line().await {
        let raw = raw.trim().to_owned();
        let mut out: Vec<String> = Vec::new();
        let (n, cmd, cs_ok) = match raw.rsplit_once('*') {
            Some((body, cs)) if body.starts_with('N') => {
                let ok = cs.parse::<u8>().ok() == Some(checksum(body));
                let (num, cmd) = body[1..].split_once(' ').unwrap_or((&body[1..], ""));
                (num.parse::<u64>().ok(), cmd.to_owned(), ok)
            }
            _ => (None, raw.clone(), true),
        };
        let is_m110 = cmd.starts_with("M110");
        if let Some(n) = n {
            if !is_m110 && m.cfg().lose.remove(&n) {
                continue; // lost on the wire: no answer at all
            }
            let corrupt = !is_m110 && m.cfg().corrupt.remove(&n);
            if !cs_ok || corrupt {
                out.push(format!("Error:checksum mismatch, Last Line: {last}"));
                out.push(format!("Resend: {}", last + 1));
                out.push("ok".into());
            } else if !is_m110 && n != last + 1 {
                out.push(format!(
                    "Error:Line Number is not Last Line Number+1, Last Line: {last}"
                ));
                out.push(format!("Resend: {}", last + 1));
                out.push("ok".into());
            }
            if !out.is_empty() {
                for l in out {
                    let _ = w.write_all(format!("{l}\n").as_bytes()).await;
                }
                continue;
            }
            last = if is_m110 { 0 } else { n };
        }
        m.push(&cmd);
        let word = cmd.split_whitespace().next().unwrap_or("").to_owned();
        match word.as_str() {
            "M115" => {
                out.push("FIRMWARE_NAME:Marlin 2.1.2.1 (Mock) SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0 MACHINE_TYPE:Mock-3 EXTRUDER_COUNT:1 UUID:x".into());
                out.push("Cap:AUTOREPORT_TEMP:0".into());
                out.push(format!("Cap:SDCARD:{}", u8::from(m.cfg().sd)));
                out.push("Cap:AUTOREPORT_SD_STATUS:0".into());
                out.push("ok".into());
            }
            "M105" => out.push("ok T:200.00 /200.00 B:60.00 /60.00 @:0 B@:0".into()),
            "M20" => {
                if m.cfg().sd {
                    out.push("Begin file list".into());
                    out.push("CUBE.GCO 4096".into());
                    out.push("End file list".into());
                } else {
                    out.push("echo:No media".into());
                }
                out.push("ok".into());
            }
            "M27" => {
                out.push("Not SD printing".into());
                out.push("ok".into());
            }
            "G28" => {
                let busy = m.cfg().busy_lines;
                for _ in 0..busy {
                    let _ = w.write_all(b"echo:busy: processing\n").await;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                out.push("ok".into());
            }
            "G1" => {
                g1s += 1;
                let delay = m.cfg().g1_delay_ms;
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                let drop_now = m.cfg().drop_after_g1 == Some(g1s);
                if drop_now {
                    m.cfg().drop_after_g1 = None;
                    m.push("#dropped");
                    return; // the connection closes before this line's ok
                }
                out.push("ok".into());
            }
            _ => out.push("ok P15 B3".into()),
        }
        for l in out {
            if w.write_all(format!("{l}\n").as_bytes()).await.is_err() {
                return;
            }
        }
    }
}

/// A mock Marlin on a localhost TCP port (accepts again after a drop).
async fn tcp_mock(m: Arc<Mock>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            tokio::spawn(serve(s, Arc::clone(&m)));
        }
    });
    port
}

fn link_to(m: &Arc<Mock>) -> (LinkHandle, tokio::task::JoinHandle<LinkEnd>) {
    let (a, b) = tokio::io::duplex(64 * 1024);
    tokio::spawn(serve(b, Arc::clone(m)));
    marlin_link::spawn(a, Duration::ZERO, |_: &str| {})
}

// ---------------------------------------------------------------------------
// Link
// ---------------------------------------------------------------------------

#[tokio::test]
async fn checksum_errors_are_resent_once_each_in_order() {
    let m = Arc::new(Mock::default());
    // Line 1 is M110 N0's successor: lines 3 and 7 arrive "corrupted" once.
    m.cfg().corrupt = [3, 7].into_iter().collect();
    let (link, _task) = link_to(&m);
    for i in 0..10 {
        link.cmd(&format!("G1 X{i}")).await.expect("cmd");
    }
    let g1 = m.executed("G1");
    let want: Vec<String> = (0..10).map(|i| format!("G1 X{i}")).collect();
    assert_eq!(g1, want, "every line executed exactly once, in order");
    assert!(m.cfg().corrupt.is_empty(), "both errors were injected");
}

#[tokio::test]
async fn busy_keepalives_keep_a_slow_command_alive() {
    let m = Arc::new(Mock::default());
    m.cfg().busy_lines = 8; // ~800 ms of busy
    let (link, _task) = link_to(&m);
    // A 300 ms timeout would expire twice without the keepalives.
    let lines = link
        .cmd_with("G28", Duration::from_millis(300))
        .await
        .expect("G28 survives on busy keepalives");
    assert_eq!(lines.last().map(String::as_str), Some("ok"));
    assert_eq!(m.executed("G28").len(), 1);
}

#[tokio::test]
async fn a_lost_line_is_sent_again_with_the_same_number() {
    let m = Arc::new(Mock::default());
    m.cfg().lose = [2].into_iter().collect();
    let (link, _task) = link_to(&m);
    link.cmd("G1 X1").await.expect("line 1");
    // Line 2 is swallowed: after the timeout it goes again and runs once.
    link.cmd_with("G1 X2", Duration::from_millis(200))
        .await
        .expect("line 2 after a resend");
    link.cmd("G1 X3").await.expect("line 3");
    assert_eq!(m.executed("G1"), vec!["G1 X1", "G1 X2", "G1 X3"]);
}

#[tokio::test]
async fn an_ok_lost_after_execution_is_not_run_twice() {
    // The mock executes line 2 but its reply never arrives: the resend with the
    // same number gets "Line Number is not Last Line Number+1" + Resend: 3 + ok,
    // which the link takes as "already done".
    let m = Arc::new(Mock::default());
    let (a, b) = tokio::io::duplex(64 * 1024);
    let mm = Arc::clone(&m);
    // A filter in front of the mock that eats the first `ok` after line 2.
    let (fa, fb) = tokio::io::duplex(64 * 1024);
    tokio::spawn(serve(fb, mm));
    tokio::spawn(async move {
        let (ar, mut aw) = tokio::io::split(b);
        let (fr, mut fw) = tokio::io::split(fa);
        let up = tokio::spawn(async move {
            let mut l = BufReader::new(ar).lines();
            while let Ok(Some(x)) = l.next_line().await {
                let _ = fw.write_all(format!("{x}\n").as_bytes()).await;
            }
        });
        let mut l = BufReader::new(fr).lines();
        let mut oks = 0;
        while let Ok(Some(x)) = l.next_line().await {
            if x.starts_with("ok") {
                oks += 1;
                // ok #1: M110, #2: line 1, #3: line 2 → dropped.
                if oks == 3 {
                    continue;
                }
            }
            let _ = aw.write_all(format!("{x}\n").as_bytes()).await;
        }
        up.abort();
    });
    let (link, _task) = marlin_link::spawn(a, Duration::ZERO, |_: &str| {});
    link.cmd("G1 X1").await.expect("1");
    link.cmd_with("G1 X2", Duration::from_millis(200))
        .await
        .expect("2 confirmed by the Resend: 3");
    link.cmd("G1 X3").await.expect("3");
    assert_eq!(m.executed("G1"), vec!["G1 X1", "G1 X2", "G1 X3"]);
}

#[tokio::test]
async fn no_answer_twice_ends_the_link() {
    let m = Arc::new(Mock::default());
    m.cfg().lose = [1].into_iter().collect();
    let (a, b) = tokio::io::duplex(1024);
    // A printer that reads but never answers anything after M110.
    tokio::spawn(async move {
        let (r, mut w) = tokio::io::split(b);
        let mut l = BufReader::new(r).lines();
        while let Ok(Some(x)) = l.next_line().await {
            if x.contains("M110") {
                let _ = w.write_all(b"ok\n").await;
            }
        }
    });
    let (link, task) = marlin_link::spawn(a, Duration::ZERO, |_: &str| {});
    let r = link.cmd_with("G1 X1", Duration::from_millis(100)).await;
    assert!(r.is_err());
    let end = task.await.expect("join");
    assert_eq!(end, LinkEnd::Timeout("G1 X1".into()));
    assert!(link.cmd("M105").await.is_err(), "the link is gone");
}

#[tokio::test]
async fn a_firmware_restart_ends_the_link_after_the_boot_grace() {
    let (a, b) = tokio::io::duplex(1024);
    let (link, task) = marlin_link::spawn(a, Duration::ZERO, |_: &str| {});
    let (_r, mut w) = tokio::io::split(b);
    w.write_all(b"ok\nstart\n").await.expect("write");
    assert_eq!(task.await.expect("join"), LinkEnd::Restarted);
    assert!(link.is_closed());
    // Within the grace window a "start" is the board booting on connect.
    let (a, b) = tokio::io::duplex(1024);
    let (link, task) = marlin_link::spawn(a, Duration::from_secs(60), |_: &str| {});
    let (r, mut w) = tokio::io::split(b);
    tokio::spawn(async move {
        let mut l = BufReader::new(r).lines();
        w.write_all(b"start\n").await.ok();
        while let Ok(Some(_)) = l.next_line().await {
            w.write_all(b"ok\n").await.ok();
        }
    });
    link.cmd("M105").await.expect("still linked");
    assert!(!task.is_finished());
}

// ---------------------------------------------------------------------------
// Pure parts
// ---------------------------------------------------------------------------

#[test]
fn addresses() {
    assert_eq!(
        parse_addr("10.0.0.11:8099"),
        Some(("10.0.0.11".into(), 8099))
    );
    assert_eq!(
        parse_addr("tcp://ender.local:8888/"),
        Some(("ender.local".into(), 8888))
    );
    assert_eq!(parse_addr("10.0.0.11"), None, "a port is needed");
    assert_eq!(parse_addr("http://x/y:80"), None);
    assert_eq!(parse_addr(":8099"), None);
}

#[test]
fn capabilities_from_m115_and_settings() {
    let fw = FirmwareInfo::from_lines([
        "FIRMWARE_NAME:Marlin bugfix-2.1.x (x) MACHINE_TYPE:Ender-3 (Simulated) EXTRUDER_COUNT:2",
        "Cap:SDCARD:1",
    ]);
    let s = MarlinSettings::from_preset("ender3").expect("preset");
    let c = caps_from(&fw, &s);
    assert_eq!(c.bed_size, Some((220.0, 220.0)));
    assert_eq!(c.nozzle_diameter, Some(0.4));
    assert_eq!(c.extruder_count, 2);
    assert_eq!(
        c.printer_model.as_deref(),
        Some("Creality Ender-3 / Ender-3 Pro")
    );
    assert!(c.webcams.is_empty(), "no camera over Marlin");
    // Custom printer: the firmware's machine type names it.
    let c = caps_from(&fw, &default_settings());
    assert_eq!(c.printer_model.as_deref(), Some("Ender-3 (Simulated)"));
}

#[test]
fn commands_as_gcode() {
    let g = |c: PrinterCommand| command_gcode(&c).expect("supported").expect("valid");
    assert_eq!(
        g(PrinterCommand::SetNozzleTemp { target: 210.0 }),
        vec!["M104 S210"]
    );
    assert_eq!(
        g(PrinterCommand::SetBedTemp { target: 60.5 }),
        vec!["M140 S60.5"]
    );
    assert_eq!(g(PrinterCommand::Home { axes: vec![] }), vec!["G28"]);
    assert_eq!(
        g(PrinterCommand::Home {
            axes: vec!["x".into(), "Y".into()]
        }),
        vec!["G28 X Y"]
    );
    assert_eq!(
        g(PrinterCommand::Jog {
            x: Some(10.0),
            y: None,
            z: Some(-0.1),
            speed: Some(3000.0)
        }),
        vec!["G91", "G1 X10 Z-0.1 F3000", "G90"]
    );
    assert_eq!(
        g(PrinterCommand::Extrude {
            length: 5.0,
            speed: 300.0
        }),
        vec!["M83", "G1 E5 F300", "M82"]
    );
    assert_eq!(
        g(PrinterCommand::Gcode {
            command: "M117 hi ; note\n\nG4 P10".into()
        }),
        vec!["M117 hi", "G4 P10"]
    );
    assert!(command_gcode(&PrinterCommand::Macro { name: "X".into() }).is_none());
    assert!(command_gcode(&PrinterCommand::Pause).is_none());
}

#[test]
fn sd_print_state_from_reports() {
    let mut s = MarlinState {
        online: true,
        ..Default::default()
    };
    // Started on the printer's screen: M27 finds it.
    s.on_line("SD printing byte 100/1000");
    assert!(s.running);
    assert_eq!(s.kind, Some(PrintKind::Sd));
    assert_eq!(s.progress(), Some(0.1));
    s.on_line("Current file: CUBE~1.GCO cube.gcode");
    assert_eq!(s.filename.as_deref(), Some("cube.gcode"));
    let st = s.to_status();
    assert_eq!(st.state, PrinterState::Printing);
    assert!(!st.streamed_by_foreman);
    assert!(st.tool_used_mm.is_empty(), "SD prints are not measured");
    s.on_line("SD printing byte 1000/1000");
    s.on_line("Done printing file");
    assert!(!s.running);
    assert_eq!(s.print_end, Some(PrintEnd::Complete));
    assert!(!s.end_guessed);
    // Stopped on the printer: "Not SD printing" before the end is a guessed cancel.
    s.on_line("SD printing byte 10/1000");
    s.on_line("Not SD printing");
    assert_eq!(s.print_end, Some(PrintEnd::Cancelled));
    assert!(s.end_guessed);
    // Temperatures and media.
    s.on_line("ok T:201.5 /200.0 B:59.0 /60.0 @:0 B@:0");
    assert_eq!(s.nozzle.as_ref().map(|t| t.actual), Some(201.5));
    assert_eq!(s.bed.as_ref().map(|t| t.target), Some(60.0));
    s.on_line("echo:No media");
    assert_eq!(s.media, Some(false));
    // A host prompt: waiting at the printer.
    s.on_line("//action:prompt_begin Filament runout");
    assert!(s.to_status().waiting_at_printer);
    s.on_line("//action:prompt_end");
    assert!(!s.to_status().waiting_at_printer);
}

#[test]
fn stream_lines_skip_comments() {
    let l = stream_lines(b"; header\nG28 ; home\n\n  M83\nG1 X1 E0.5\n(comment)\n");
    assert_eq!(l, vec!["G28", "M83", "G1 X1 E0.5"]);
}

// ---------------------------------------------------------------------------
// Driver against the mock over TCP
// ---------------------------------------------------------------------------

fn driver(port: u16, settings: MarlinSettings) -> (MarlinDriver, broadcast::Receiver<ServerEvent>) {
    let (tx, rx) = broadcast::channel(4096);
    let d = MarlinDriver::new(
        MarlinConfig {
            printer_id: 7,
            host: "127.0.0.1".into(),
            port,
            settings,
        },
        Arc::new(tx),
    );
    (d, rx)
}

/// Wait until the driver's status passes `f` (5 s).
async fn wait_status(
    d: &MarlinDriver,
    what: &str,
    f: impl Fn(&PrinterStatus) -> bool,
) -> PrinterStatus {
    for _ in 0..250 {
        let s = d.current_status().await.expect("status");
        if f(&s) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!(
        "timed out waiting for {what}: {:?}",
        d.current_status().await
    );
}

const FILE: &str = "; test\nM83\nG92 E0\nG1 X10 E2.0\nG1 X20 E-0.5 ; retract\nG1 X20 E0.5\nT1\nG1 X30 E3\nG1 X40 E1\nT0\nG1 X50 E1.5\n";

async fn stage(d: &MarlinDriver, name: &str, body: &str) -> String {
    d.shared
        .staged
        .lock()
        .await
        .insert(name.into(), Arc::new(body.as_bytes().to_vec()));
    format!("{STREAM_PREFIX}{name}")
}

#[tokio::test]
async fn streams_a_file_with_resends_and_counts_extrusion_per_tool() {
    let m = Arc::new(Mock::default());
    let port = tcp_mock(Arc::clone(&m)).await;
    let (d, _rx) = driver(port, default_settings());
    let caps = d.connect().await.expect("connect");
    assert_eq!(
        caps.firmware_version.as_deref(),
        Some("Marlin 2.1.2.1 (Mock)")
    );
    wait_status(&d, "online", |s| s.state == PrinterState::Idle).await;
    // Corrupt two of the file's lines in flight (line numbers counted from M110 N0:
    // M115, M20 come first, so they are well inside the file).
    let n0 = m.log().len() as u64; // commands so far ≈ lines so far
    m.cfg().corrupt = [n0 + 2, n0 + 5].into_iter().collect();
    let path = stage(&d, "part.gcode", FILE).await;
    d.start_print(&path).await.expect("start");
    let s = wait_status(&d, "complete", |s| s.print_end == Some(PrintEnd::Complete)).await;
    assert_eq!(s.state, PrinterState::Idle);
    assert_eq!(s.progress, Some(1.0));
    assert_eq!(s.filename.as_deref(), Some("part.gcode"));
    // Tool 0: 2 − 0.5 + 0.5 + 1.5 = 3.5; tool 1: 3 + 1 = 4.
    assert_eq!(s.tool_used_mm, vec![3.5, 4.0]);
    assert_eq!(s.filament_used_mm, Some(7.5));
    // Every file line ran exactly once, in order, then M400.
    let g1 = m.executed("G1");
    assert_eq!(g1.len(), 6, "{g1:?}");
    assert_eq!(g1[0], "G1 X10 E2.0");
    assert!(m.executed("M400").len() == 1);
    assert!(!s.streamed_by_foreman, "done streaming");
    d.disconnect().await.expect("disconnect");
}

#[tokio::test]
async fn a_dropped_link_mid_stream_fails_the_print_at_the_last_acked_line() {
    let m = Arc::new(Mock::default());
    m.cfg().drop_after_g1 = Some(3); // the 3rd G1 never gets its ok
    let port = tcp_mock(Arc::clone(&m)).await;
    let (d, mut rx) = driver(port, default_settings());
    d.connect().await.expect("connect");
    wait_status(&d, "online", |s| s.state == PrinterState::Idle).await;
    let path = stage(&d, "part.gcode", FILE).await;
    d.start_print(&path).await.expect("start");
    // The published end: idle (not offline yet) with an error end and the last
    // acknowledged line's progress; then offline.
    let mut ended: Option<PrinterStatus> = None;
    let mut offline_after = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && !offline_after {
        let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await else {
            continue;
        };
        if let ServerEvent::PrinterStatus { status, .. } = ev {
            if ended.is_none() && status.print_end == Some(PrintEnd::Error) {
                assert_eq!(
                    status.state,
                    PrinterState::Idle,
                    "the job closes on this one"
                );
                ended = Some(status);
            } else if ended.is_some() && status.state == PrinterState::Offline {
                offline_after = true;
            }
        }
    }
    let ended = ended.expect("an error end was published");
    assert!(offline_after, "then offline");
    // File lines: M83, G92 E0, G1 E2.0, G1 E-0.5 acknowledged; the 3rd G1 (E0.5) not.
    assert_eq!(ended.progress, Some(4.0 / 10.0));
    assert_eq!(ended.tool_used_mm, vec![1.5]);
    let msg = ended.print_message.unwrap_or_default();
    assert!(msg.contains("line 4 of 10"), "{msg}");
    // It reconnects and switches the heaters off (the stream left them on).
    wait_status(&d, "back online", |s| s.state == PrinterState::Idle).await;
    for _ in 0..100 {
        if m.executed("M104").iter().any(|c| c == "M104 S0") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let log = m.log();
    let second = log
        .iter()
        .rposition(|c| c == "#connect")
        .expect("reconnected");
    assert!(
        log[second..].iter().any(|c| c == "M104 S0")
            && log[second..].iter().any(|c| c == "M140 S0"),
        "heaters off after reconnect: {:?}",
        &log[second..]
    );
    // The rest of the file was not sent after reconnecting.
    assert!(!log[second..].iter().any(|c| c.starts_with("G1 X30")));
    let st = d.current_status().await.expect("status");
    assert_eq!(st.print_end, Some(PrintEnd::Error), "the end stays visible");
    d.disconnect().await.expect("disconnect");
}

#[tokio::test]
async fn pause_resume_and_cancel_a_stream() {
    let m = Arc::new(Mock::default());
    m.cfg().g1_delay_ms = 40;
    let port = tcp_mock(Arc::clone(&m)).await;
    let mut settings = default_settings();
    settings.pause_gcode = Some("M117 paused".into());
    settings.resume_gcode = Some("M117 resumed".into());
    let (d, _rx) = driver(port, settings);
    d.connect().await.expect("connect");
    wait_status(&d, "online", |s| s.state == PrinterState::Idle).await;
    let body: String = (0..200).map(|i| format!("G1 X{i} E0.1\n")).collect();
    let path = stage(&d, "long.gcode", &body).await;
    d.start_print(&path).await.expect("start");
    let s = wait_status(&d, "printing", |s| s.state == PrinterState::Printing).await;
    assert!(s.streamed_by_foreman);
    tokio::time::sleep(Duration::from_millis(200)).await;
    d.send_command(PrinterCommand::Pause).await.expect("pause");
    wait_status(&d, "paused", |s| s.state == PrinterState::Paused).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let held = m.executed("G1").len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(m.executed("G1").len(), held, "nothing sent while paused");
    assert!(m.log().iter().any(|c| c == "M117 paused"));
    d.send_command(PrinterCommand::Resume)
        .await
        .expect("resume");
    wait_status(&d, "printing again", |s| s.state == PrinterState::Printing).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(m.executed("G1").len() > held, "streaming again");
    assert!(m.log().iter().any(|c| c == "M117 resumed"));
    // Jog is refused while printing.
    assert!(d
        .send_command(PrinterCommand::Home { axes: vec![] })
        .await
        .is_err());
    d.send_command(PrinterCommand::Cancel)
        .await
        .expect("cancel");
    let s = wait_status(&d, "cancelled", |s| {
        s.print_end == Some(PrintEnd::Cancelled)
    })
    .await;
    assert_eq!(s.state, PrinterState::Idle);
    assert!(s.progress.is_some_and(|p| p > 0.0 && p < 1.0));
    let streamed = || m.log().iter().filter(|c| c.starts_with("G1 X")).count();
    let sent = streamed();
    assert!(sent < 200);
    // The cancel G-code followed the last streamed line: heaters off, motors off.
    let log = m.log();
    let last_g1 = log.iter().rposition(|c| c.starts_with("G1 X")).unwrap_or(0);
    let after: Vec<&String> = log[last_g1..].iter().collect();
    for c in ["M104 S0", "M140 S0", "M107", "M84"] {
        assert!(after.iter().any(|a| *a == c), "{c} in {after:?}");
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(streamed(), sent, "nothing streamed after the cancel");
    d.disconnect().await.expect("disconnect");
}

#[tokio::test]
async fn sd_mode_lists_starts_and_cancels() {
    let m = Arc::new(Mock::default());
    m.cfg().sd = true;
    let port = tcp_mock(Arc::clone(&m)).await;
    let mut settings = default_settings();
    settings.print_mode = MarlinPrintMode::Sd;
    let (d, _rx) = driver(port, settings);
    d.connect().await.expect("connect");
    wait_status(&d, "online", |s| s.state == PrinterState::Idle).await;
    let files = d.list_files(None).await.expect("list");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "CUBE.GCO");
    d.start_print("CUBE.GCO").await.expect("start");
    assert!(m.log().iter().any(|c| c == "M23 /CUBE.GCO"));
    assert!(m.log().iter().any(|c| c == "M24"));
    let s = d.current_status().await.expect("status");
    assert_eq!(s.state, PrinterState::Printing);
    assert!(!s.streamed_by_foreman);
    d.send_command(PrinterCommand::Cancel)
        .await
        .expect("cancel");
    assert!(m.log().iter().any(|c| c == "M524"));
    let s = d.current_status().await.expect("status");
    assert_eq!(s.print_end, Some(PrintEnd::Cancelled));
    d.disconnect().await.expect("disconnect");
}
