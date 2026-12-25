//! Marlin over TCP: a raw G-code socket (ESP3D / ser2net bridge, the Marlin
//! simulator), the Marlin serial protocol on top ([`super::marlin_link`]).
//!
//! On connect: `M110 N0`, `M115` (firmware and `Cap:` flags), temperature autoreport
//! (`M155 S2`) and SD status autoreport (`M27 S2`) when the firmware has them;
//! otherwise `M105` / `M27` are polled every [`POLL`] between the lines of a running
//! stream. A lost socket or a firmware restart drops the link; the driver reconnects
//! with backoff.
//!
//! Printing, two modes ([`MarlinPrintMode`]):
//! - **Stream** (default): Foreman sends the file line by line, one line per `ok`.
//!   Progress = lines acknowledged / lines. Extrusion is counted exactly per tool
//!   from the acknowledged lines ([`ECounter`], `filament.usage = foreman_stream`).
//!   Pause = stop sending (+ the configured pause G-code), cancel = stop sending + the
//!   cancel G-code. If the link drops mid-stream the print stops at a known line: it
//!   ends as an error with the last acknowledged line as its progress, and heaters
//!   are switched off when the printer answers again.
//! - **SD**: a file on the printer's SD card runs on the printer (`M23`/`M24`),
//!   progress from `M27` bytes (`foreman_progress`); pause `M25`, resume `M24`,
//!   cancel `M524`. Uploading to SD (`M28`) works but is slow.
//!
//! Marlin reports no bed size or nozzle reliably: they come from the printer's
//! settings (a model preset when it was added).

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use tokio::{
    net::TcpStream,
    sync::{broadcast, watch, Mutex, RwLock},
};
use tracing::{debug, info, warn};

use super::{
    marlin_link::{self, LinkEnd, LinkHandle},
    marlin_proto::{
        clean_line, host_action, parse_sd, parse_temps, ECounter, FirmwareInfo, SdReport,
    },
};
use crate::{
    domain::{MarlinPrintMode, MarlinSettings},
    driver::{PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile},
    error::AppError,
    events::{
        ConnectionEvent, ConnectionEventKind, PrintEnd, PrinterState, PrinterStatus, ServerEvent,
        TempReading,
    },
    storage::PrinterStorage,
};

/// Poll interval for temperatures / SD status the firmware doesn't autoreport.
pub const POLL: Duration = Duration::from_millis(2500);
/// Status publish interval while printing (progress moves every line).
const PUBLISH_EVERY: Duration = Duration::from_secs(1);
/// TCP connect timeout.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A `start` line this soon after connecting is the board booting because we
/// connected (serial bridges that reset on connect), not a restart mid-session.
const BOOT_GRACE: Duration = Duration::from_secs(10);
/// A link that lasted this long was stable: the next reconnect starts quickly again.
const STABLE_LINK: Duration = Duration::from_secs(30);
/// How often the SD card's presence is re-read while idle.
const MEDIA_REFRESH: Duration = Duration::from_secs(60);
/// `start_print` path prefix of a file staged for streaming.
pub const STREAM_PREFIX: &str = "foreman-stream/";
/// Largest file Foreman stages in memory for streaming.
pub const MAX_STREAM_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct MarlinConfig {
    pub printer_id: i64,
    pub host: String,
    pub port: u16,
    pub settings: MarlinSettings,
}

/// `host:port` (a `tcp://` prefix allowed). The port is required: bridges use
/// different ones (ESP3D 8888, ser2net as configured).
pub fn parse_addr(input: &str) -> Option<(String, u16)> {
    let s = input.trim();
    let s = s
        .strip_prefix("tcp://")
        .or_else(|| s.strip_prefix("telnet://"))
        .unwrap_or(s);
    let s = s.trim_end_matches('/');
    let (host, port) = s.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']).trim();
    let port: u16 = port.trim().parse().ok().filter(|p| *p > 0)?;
    (!host.is_empty() && !host.contains('/')).then(|| (host.to_owned(), port))
}

/// Settings for a printer stored without any (fallback: stream mode, bed unknown
/// to Foreman until set).
pub fn default_settings() -> MarlinSettings {
    MarlinSettings {
        model: None,
        bed_x: 220.0,
        bed_y: 220.0,
        bed_z: None,
        nozzle_diameter: 0.4,
        print_mode: MarlinPrintMode::Stream,
        pause_gcode: None,
        resume_gcode: None,
        cancel_gcode: None,
    }
}

/// Capabilities from `M115` and the printer's settings.
pub fn caps_from(fw: &FirmwareInfo, settings: &MarlinSettings) -> PrinterCapabilities {
    PrinterCapabilities {
        bed_size: Some((settings.bed_x, settings.bed_y)),
        extruder_count: fw.extruder_count.unwrap_or(1).max(1),
        firmware_version: fw.name.clone(),
        nozzle_diameter: Some(settings.nozzle_diameter),
        printer_model: settings
            .model_name()
            .map(str::to_owned)
            .or_else(|| fw.machine_type.clone()),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// State (pure)
// ---------------------------------------------------------------------------

/// Which kind of print is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintKind {
    Stream,
    Sd,
}

/// What the driver knows, from reply lines and its own streaming.
#[derive(Debug, Clone, Default)]
pub struct MarlinState {
    pub online: bool,
    pub nozzle: Option<TempReading>,
    pub bed: Option<TempReading>,
    /// The running (or last) print.
    pub kind: Option<PrintKind>,
    pub running: bool,
    pub paused: bool,
    pub cancelling: bool,
    pub filename: Option<String>,
    pub started: Option<Instant>,
    /// Stream: lines in the file and lines the printer acknowledged.
    pub total_lines: usize,
    pub acked: usize,
    pub tool_used_mm: Vec<f64>,
    /// SD: bytes printed / file size.
    pub sd_done: u64,
    pub sd_total: u64,
    /// SD card in (None = not known / no SD support).
    pub media: Option<bool>,
    pub print_end: Option<PrintEnd>,
    pub print_message: Option<String>,
    pub end_guessed: bool,
    /// `M117` / `//action:notification` text.
    pub display: Option<String>,
    /// The printer waits for the user (`//action:paused`, a prompt, `M0`).
    pub waiting: bool,
    /// A stream stopped because the link dropped: heaters go off on reconnect.
    pub safe_off_pending: bool,
}

impl MarlinState {
    /// Merge one line the printer sent (any line, answer or not).
    pub fn on_line(&mut self, line: &str) {
        if let Some(t) = parse_temps(line) {
            if let Some(&(a, tg)) = t.tools.first() {
                self.nozzle = Some(TempReading {
                    actual: a,
                    target: tg,
                });
            }
            if let Some((a, tg)) = t.bed {
                self.bed = Some(TempReading {
                    actual: a,
                    target: tg,
                });
            }
            return;
        }
        if let Some(sd) = parse_sd(line) {
            self.on_sd(sd);
            return;
        }
        if let Some(a) = host_action(line) {
            let lower = a.to_ascii_lowercase();
            if let Some(msg) = a.strip_prefix("notification") {
                let m = msg.trim();
                self.display = (!m.is_empty()).then(|| m.to_owned());
            } else if lower.starts_with("prompt_begin") || lower == "paused" {
                self.waiting = true;
            } else if lower.starts_with("prompt_end") || lower == "resumed" {
                self.waiting = false;
            }
            return;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("echo:busy: paused for user") {
            self.waiting = true;
        }
    }

    fn on_sd(&mut self, sd: SdReport) {
        match sd {
            SdReport::Printing { done, total } => {
                self.media = Some(true);
                if self.kind != Some(PrintKind::Stream) || !self.running {
                    if !self.running {
                        // An SD print (started here or on the printer's screen).
                        self.begin(PrintKind::Sd, None);
                    }
                    self.sd_done = done;
                    self.sd_total = total;
                }
            }
            SdReport::NotPrinting => {
                if self.running && self.kind == Some(PrintKind::Sd) {
                    // Gone without "Done printing file": finished if all bytes ran,
                    // else stopped on the printer (a guess either way).
                    let done = self.sd_total > 0 && self.sd_done >= self.sd_total;
                    self.end(
                        if done {
                            PrintEnd::Complete
                        } else {
                            PrintEnd::Cancelled
                        },
                        None,
                        true,
                    );
                }
            }
            SdReport::Done => {
                if self.kind == Some(PrintKind::Sd) && self.running {
                    self.sd_done = self.sd_total;
                    self.end(PrintEnd::Complete, None, false);
                }
            }
            SdReport::CurrentFile(name) => {
                if self.kind == Some(PrintKind::Sd) && self.filename.is_none() {
                    self.filename = Some(name);
                }
            }
            SdReport::Opened { name, size } => {
                if let Some(s) = size {
                    self.sd_total = s;
                }
                if self.filename.is_none() {
                    self.filename = Some(name);
                }
            }
            SdReport::NoMedia => self.media = Some(false),
            SdReport::MediaOk => self.media = Some(true),
            SdReport::OpenFailed(_) => {}
        }
    }

    /// A print begins.
    pub fn begin(&mut self, kind: PrintKind, filename: Option<String>) {
        self.kind = Some(kind);
        self.running = true;
        self.paused = false;
        self.cancelling = false;
        self.filename = filename;
        self.started = Some(Instant::now());
        self.total_lines = 0;
        self.acked = 0;
        self.tool_used_mm.clear();
        self.sd_done = 0;
        self.sd_total = 0;
        self.print_end = None;
        self.print_message = None;
        self.end_guessed = false;
        self.waiting = false;
    }

    /// The running print ended.
    pub fn end(&mut self, end: PrintEnd, message: Option<String>, guessed: bool) {
        if !self.running {
            return;
        }
        self.running = false;
        self.paused = false;
        self.cancelling = false;
        self.print_end = Some(end);
        self.print_message = message;
        self.end_guessed = guessed;
    }

    pub fn progress(&self) -> Option<f64> {
        match self.kind? {
            PrintKind::Stream if self.total_lines > 0 => {
                Some((self.acked as f64 / self.total_lines as f64).clamp(0.0, 1.0))
            }
            PrintKind::Sd if self.sd_total > 0 => {
                Some((self.sd_done as f64 / self.sd_total as f64).clamp(0.0, 1.0))
            }
            _ => None,
        }
    }

    pub fn streaming(&self) -> bool {
        self.running && self.kind == Some(PrintKind::Stream)
    }

    pub fn to_status(&self) -> PrinterStatus {
        let state = if !self.online {
            PrinterState::Offline
        } else if self.running && self.paused {
            PrinterState::Paused
        } else if self.running {
            PrinterState::Printing
        } else {
            // A failed stream ends idle with `print_end: error`: the printer itself
            // is fine and can take the next job once the plate is cleared.
            PrinterState::Idle
        };
        let message = if self.cancelling {
            Some("Cancelling…".to_owned())
        } else if self.online && self.waiting {
            Some(
                self.display
                    .clone()
                    .unwrap_or_else(|| "Waiting for an answer on the printer's screen".into()),
            )
        } else if !self.running && self.print_end == Some(PrintEnd::Error) {
            self.print_message.clone()
        } else {
            self.display.clone()
        };
        let stream = self.kind == Some(PrintKind::Stream);
        PrinterStatus {
            state,
            nozzle: self.nozzle.clone(),
            bed: self.bed.clone(),
            progress: self.progress(),
            filename: self.filename.clone(),
            print_duration: self.started.map(|s| s.elapsed().as_secs_f64().round()),
            display_message: message,
            layer: None,
            total_layers: None,
            remaining_time: None,
            fans: None,
            ams_trays: Vec::new(),
            tray_identity: Vec::new(),
            hms_codes: Vec::new(),
            print_end: self.print_end,
            print_message: self.print_message.clone(),
            filament_used_mm: (stream && !self.tool_used_mm.is_empty())
                .then(|| self.tool_used_mm.iter().sum()),
            tool_estimates_mm: Vec::new(),
            print_end_guessed: self.end_guessed,
            waiting_at_printer: self.online && self.waiting,
            filament_runout: None,
            tool_used_mm: if stream {
                self.tool_used_mm.clone()
            } else {
                Vec::new()
            },
            tool_progress: Vec::new(),
            streamed_by_foreman: self.online && self.streaming(),
            dialog: None,
            printer_material: None,
            gcode: None,
            machine: None,
            motion: None,
        }
    }
}

/// The lines Foreman streams from a G-code file (comments and blanks dropped).
pub fn stream_lines(data: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(data)
        .lines()
        .filter_map(clean_line)
        .collect()
}

/// Marlin G-code for a command (None: this driver can't do it).
pub fn command_gcode(cmd: &PrinterCommand) -> Option<Result<Vec<String>, AppError>> {
    let f = |v: f64| {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    Some(Ok(match cmd {
        PrinterCommand::SetNozzleTemp { target } => vec![format!("M104 S{}", f(*target))],
        PrinterCommand::SetBedTemp { target } => vec![format!("M140 S{}", f(*target))],
        PrinterCommand::Home { axes } => {
            let axes: Vec<String> = axes
                .iter()
                .map(|a| a.trim().to_ascii_uppercase())
                .filter(|a| matches!(a.as_str(), "X" | "Y" | "Z"))
                .collect();
            if axes.is_empty() {
                vec!["G28".into()]
            } else {
                vec![format!("G28 {}", axes.join(" "))]
            }
        }
        PrinterCommand::Jog { x, y, z, speed } => {
            let mut mv = String::from("G1");
            for (k, v) in [("X", x), ("Y", y), ("Z", z)] {
                if let Some(v) = v {
                    mv.push_str(&format!(" {k}{}", f(*v)));
                }
            }
            if mv == "G1" {
                return Some(Err(AppError::InvalidInput("jog: no axis given".into())));
            }
            if let Some(s) = speed {
                mv.push_str(&format!(" F{}", f(*s)));
            }
            vec!["G91".into(), mv, "G90".into()]
        }
        PrinterCommand::MotorsOff => vec!["M84".into()],
        PrinterCommand::Extrude { length, speed } => vec![
            "M83".into(),
            format!("G1 E{} F{}", f(*length), f(*speed)),
            "M82".into(),
        ],
        PrinterCommand::BabyStep { offset } => vec![format!("M290 Z{}", f(*offset))],
        PrinterCommand::Gcode { command } => {
            let lines: Vec<String> = command.lines().filter_map(clean_line).collect();
            if lines.is_empty() {
                return Some(Err(AppError::InvalidInput("no G-code to send".into())));
            }
            lines
        }
        PrinterCommand::EmergencyStop => vec!["M112".into()],
        PrinterCommand::Pause
        | PrinterCommand::Resume
        | PrinterCommand::Cancel
        | PrinterCommand::SetLight { .. }
        | PrinterCommand::SetSpeedLevel { .. }
        | PrinterCommand::SetFan { .. }
        | PrinterCommand::SetToolTemp { .. }
        | PrinterCommand::SetChamberTemp { .. }
        | PrinterCommand::Macro { .. }
        | PrinterCommand::DialogAction { .. } => return None,
    }))
}

/// Commands that move the machine: refused while a print runs.
pub fn moves_machine(cmd: &PrinterCommand) -> bool {
    matches!(
        cmd,
        PrinterCommand::Home { .. }
            | PrinterCommand::Jog { .. }
            | PrinterCommand::Extrude { .. }
            | PrinterCommand::MotorsOff
    )
}

// ---------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------

/// Control of the running stream.
struct StreamCtl {
    pause: watch::Sender<bool>,
    cancel: Arc<AtomicBool>,
}

pub(crate) struct Shared {
    pub(crate) config: MarlinConfig,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    st: std::sync::Mutex<MarlinState>,
    pub(crate) link: RwLock<Option<LinkHandle>>,
    fw: std::sync::Mutex<FirmwareInfo>,
    caps: RwLock<Option<PrinterCapabilities>>,
    stream: Mutex<Option<StreamCtl>>,
    /// Files staged for streaming, by name.
    pub(crate) staged: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    last_published: Mutex<Option<(String, Instant)>>,
}

/// Lock a std mutex, carrying on after a panic elsewhere poisoned it.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub(crate) fn state(&self) -> MarlinState {
        lock(&self.st).clone()
    }

    fn update<R>(&self, f: impl FnOnce(&mut MarlinState) -> R) -> R {
        f(&mut lock(&self.st))
    }

    pub(crate) fn firmware(&self) -> FirmwareInfo {
        lock(&self.fw).clone()
    }

    pub(crate) async fn link(&self) -> Result<LinkHandle, AppError> {
        self.link
            .read()
            .await
            .clone()
            .filter(|l| !l.is_closed())
            .ok_or_else(|| AppError::Driver("the Marlin printer is not connected".into()))
    }

    /// Publish the status if it changed; while printing at most every
    /// [`PUBLISH_EVERY`] unless `force`.
    async fn publish(&self, force: bool) {
        let status = self.state().to_status();
        let key = serde_json::to_string(&status).unwrap_or_default();
        let mut last = self.last_published.lock().await;
        if let Some((k, at)) = last.as_ref() {
            if *k == key {
                return;
            }
            let busy = matches!(status.state, PrinterState::Printing);
            if busy && !force && at.elapsed() < PUBLISH_EVERY {
                return;
            }
        }
        *last = Some((key, Instant::now()));
        let _ = self.bus_tx.send(ServerEvent::PrinterStatus {
            printer_id: self.config.printer_id,
            status,
        });
    }

    fn connection(&self, kind: ConnectionEventKind) {
        let _ = self.bus_tx.send(ServerEvent::PrinterConnection {
            printer_id: self.config.printer_id,
            event: ConnectionEvent {
                kind,
                active_path: None,
            },
        });
    }

    /// Send lines one by one (stops at the first error).
    async fn send_lines(&self, lines: &[String]) -> Result<(), AppError> {
        let link = self.link().await?;
        for l in lines {
            link.cmd(l).await?;
        }
        Ok(())
    }

    /// After connecting: firmware info, autoreports, SD card.
    async fn init(&self, link: &LinkHandle) -> Result<(), AppError> {
        let lines = link.cmd("M115").await?;
        let fw = FirmwareInfo::from_lines(lines.iter().map(String::as_str));
        if !fw.is_marlin() {
            warn!(
                printer_id = self.config.printer_id,
                firmware = ?fw.name,
                "marlin: M115 does not name Marlin; carrying on"
            );
        }
        if fw.cap("AUTOREPORT_TEMP") {
            link.cmd("M155 S2").await?;
        }
        if fw.cap("AUTOREPORT_SD_STATUS") {
            link.cmd("M27 S2").await?;
        }
        let caps = caps_from(&fw, &self.config.settings);
        let sd = fw.cap("SDCARD");
        *lock(&self.fw) = fw;
        *self.caps.write().await = Some(caps);
        if sd {
            self.refresh_media(link).await;
        } else {
            self.update(|s| s.media = None);
        }
        // A stream that stopped when the link dropped left the heaters on.
        if self.update(|s| std::mem::take(&mut s.safe_off_pending)) {
            warn!(
                printer_id = self.config.printer_id,
                "marlin: the last stream stopped when the link dropped; heaters off"
            );
            for c in ["M104 S0", "M140 S0", "M107"] {
                link.cmd(c).await?;
            }
        }
        Ok(())
    }

    /// Is an SD card in? (`M20` answers `No media` when not.)
    async fn refresh_media(&self, link: &LinkHandle) {
        match link.cmd("M20").await {
            Ok(lines) => {
                let none = lines
                    .iter()
                    .any(|l| matches!(parse_sd(l), Some(SdReport::NoMedia)));
                self.update(|s| s.media = Some(!none));
            }
            Err(e) => debug!(printer_id = self.config.printer_id, "marlin M20: {e}"),
        }
    }

    /// One poll: what the firmware doesn't autoreport.
    async fn poll(&self, link: &LinkHandle, media_at: &mut Instant) {
        let fw = self.firmware();
        if !fw.cap("AUTOREPORT_TEMP") {
            if let Err(e) = link.cmd("M105").await {
                debug!(printer_id = self.config.printer_id, "marlin M105: {e}");
            }
        }
        if !fw.cap("SDCARD") {
            return;
        }
        let st = self.state();
        let sd_running = st.running && st.kind == Some(PrintKind::Sd);
        // SD status: our SD print, or one started on the printer's screen.
        let poll_sd = (sd_running && !fw.cap("AUTOREPORT_SD_STATUS"))
            || (!st.running && st.media == Some(true));
        // `on_line` reads the answers; a print found here was started on the
        // printer's screen, and `M27 C` names its file.
        if poll_sd && link.cmd("M27").await.is_ok() && !st.running && self.state().running {
            info!(
                printer_id = self.config.printer_id,
                "marlin: SD print started on the printer"
            );
            let _ = link.cmd("M27 C").await;
        }
        if !st.running && media_at.elapsed() >= MEDIA_REFRESH {
            *media_at = Instant::now();
            self.refresh_media(link).await;
        }
    }

    /// The link ended: a running stream stops where the printer last confirmed.
    async fn link_lost(&self, why: &LinkEnd) {
        *self.link.write().await = None;
        let failed = self.update(|s| {
            if s.streaming() {
                let msg = format!(
                    "Connection to the printer lost ({why}) at line {} of {}; the print stopped there",
                    s.acked, s.total_lines
                );
                s.end(PrintEnd::Error, Some(msg), false);
                s.safe_off_pending = true;
                true
            } else {
                false
            }
        });
        if failed {
            // Let the stream task go, then show the failed print before "offline".
            if let Some(ctl) = self.stream.lock().await.take() {
                ctl.cancel.store(true, Ordering::SeqCst);
                let _ = ctl.pause.send(false);
            }
            self.publish(true).await;
        }
        self.update(|s| s.online = false);
        self.publish(true).await;
    }

    async fn run(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let id = self.config.printer_id;
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let mut wait = Duration::from_secs(1);
        let mut was_online = false;
        loop {
            if *shutdown.borrow() {
                break;
            }
            let stream =
                match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr)).await {
                    Ok(Ok(s)) => Some(s),
                    Ok(Err(e)) => {
                        debug!(printer_id = id, "marlin connect {addr}: {e}");
                        None
                    }
                    Err(_) => {
                        debug!(printer_id = id, "marlin connect {addr}: timed out");
                        None
                    }
                };
            if let Some(stream) = stream {
                let _ = stream.set_nodelay(true);
                let me = Arc::clone(&self);
                let (link, mut task) = marlin_link::spawn(stream, BOOT_GRACE, move |l: &str| {
                    me.update(|s| s.on_line(l));
                });
                match self.init(&link).await {
                    Ok(()) => {
                        *self.link.write().await = Some(link.clone());
                        self.update(|s| s.online = true);
                        info!(printer_id = id, "marlin: connected to {addr}");
                        self.connection(ConnectionEventKind::Online);
                        was_online = true;
                        let connected_at = Instant::now();
                        self.publish(true).await;
                        let mut media_at = Instant::now();
                        let mut tick = tokio::time::interval(POLL);
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        let end = loop {
                            tokio::select! {
                                r = &mut task => break r.unwrap_or(LinkEnd::Closed("link task failed".into())),
                                _ = tick.tick() => {
                                    self.poll(&link, &mut media_at).await;
                                    self.publish(false).await;
                                }
                                _ = shutdown.changed() => {
                                    if *shutdown.borrow() {
                                        break LinkEnd::Shutdown;
                                    }
                                }
                            }
                        };
                        if end == LinkEnd::Shutdown {
                            task.abort();
                            break;
                        }
                        warn!(printer_id = id, "marlin: link ended: {end}");
                        // A link that drops soon after connecting (a Marlin bridge takes one
                        // client: another program, or a second printer on this address,
                        // connected) keeps backing off instead of reconnecting every second.
                        if connected_at.elapsed() >= STABLE_LINK {
                            wait = Duration::from_secs(1);
                        } else {
                            warn!(printer_id = id, "marlin: {addr} dropped us soon after connecting; is another client connected to it? retrying in {wait:?}");
                        }
                        self.link_lost(&end).await;
                        self.connection(ConnectionEventKind::Offline);
                    }
                    Err(e) => {
                        task.abort();
                        debug!(printer_id = id, "marlin init: {e}");
                        if was_online {
                            was_online = false;
                        }
                        self.update(|s| s.online = false);
                        self.publish(true).await;
                    }
                }
            } else if was_online {
                was_online = false;
                self.update(|s| s.online = false);
                self.publish(true).await;
            } else {
                self.publish(false).await;
            }
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = shutdown.changed() => {}
            }
            wait = (wait * 2).min(Duration::from_secs(15));
        }
        self.update(|s| s.online = false);
    }

    // -- Streaming ----------------------------------------------------------

    async fn start_stream(
        self: &Arc<Self>,
        name: &str,
        data: Arc<Vec<u8>>,
    ) -> Result<(), AppError> {
        let link = self.link().await?;
        if self.state().running {
            return Err(AppError::InvalidInput(
                "the printer is already printing".into(),
            ));
        }
        let lines = stream_lines(&data);
        if lines.is_empty() {
            return Err(AppError::InvalidInput(format!("{name} has no G-code")));
        }
        let (pause_tx, pause_rx) = watch::channel(false);
        let cancel = Arc::new(AtomicBool::new(false));
        *self.stream.lock().await = Some(StreamCtl {
            pause: pause_tx,
            cancel: Arc::clone(&cancel),
        });
        let total = lines.len();
        self.update(|s| {
            s.begin(PrintKind::Stream, Some(name.to_owned()));
            s.total_lines = total;
        });
        info!(printer_id = self.config.printer_id, file = %name, lines = total, "marlin: streaming");
        self.publish(true).await;
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.stream_task(link, lines, pause_rx, cancel).await;
        });
        Ok(())
    }

    async fn stream_task(
        self: Arc<Self>,
        link: LinkHandle,
        lines: Vec<String>,
        mut pause: watch::Receiver<bool>,
        cancel: Arc<AtomicBool>,
    ) {
        let id = self.config.printer_id;
        let mut counter = ECounter::default();
        let mut i = 0;
        while i < lines.len() {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            if *pause.borrow() {
                if pause.changed().await.is_err() {
                    break;
                }
                continue;
            }
            let line = &lines[i];
            match link.cmd(line).await {
                Ok(_) => {
                    counter.feed(line);
                    i += 1;
                    let used = counter.per_tool();
                    self.update(|s| {
                        if s.streaming() {
                            s.acked = i;
                            s.tool_used_mm = used;
                        }
                    });
                    self.publish(false).await;
                }
                Err(e) => {
                    // The link is gone: link_lost records where the print stopped.
                    warn!(printer_id = id, line = i + 1, "marlin stream: {e}");
                    return;
                }
            }
        }
        if cancel.load(Ordering::SeqCst) {
            // Cancelled (or the link dropped, which link_lost handled).
            if !self.state().streaming() {
                return;
            }
            let lines = self.config.settings.cancel_lines();
            for l in &lines {
                if let Err(e) = link.cmd(l).await {
                    warn!(printer_id = id, "marlin cancel G-code: {e}");
                    break;
                }
            }
            info!(printer_id = id, acked = i, "marlin: stream cancelled");
            self.update(|s| s.end(PrintEnd::Cancelled, None, false));
        } else {
            // Everything sent: wait for the moves to finish.
            if let Err(e) = link.cmd("M400").await {
                warn!(printer_id = id, "marlin M400 at the end: {e}");
                return;
            }
            info!(printer_id = id, lines = i, "marlin: stream finished");
            self.update(|s| s.end(PrintEnd::Complete, None, false));
        }
        *self.stream.lock().await = None;
        self.publish(true).await;
    }

    async fn pause(&self) -> Result<(), AppError> {
        let st = self.state();
        if !st.running {
            return Err(AppError::InvalidInput("no print is running".into()));
        }
        match st.kind {
            Some(PrintKind::Stream) => {
                if let Some(ctl) = self.stream.lock().await.as_ref() {
                    let _ = ctl.pause.send(true);
                }
                self.update(|s| s.paused = true);
                self.publish(true).await;
                // The stream holds after the line in flight; then the pause G-code.
                let lines = self.config.settings.pause_lines();
                self.send_lines(&lines).await
            }
            Some(PrintKind::Sd) => {
                self.send_lines(&["M25".into()]).await?;
                self.update(|s| s.paused = true);
                Ok(())
            }
            None => Ok(()),
        }
    }

    async fn resume(&self) -> Result<(), AppError> {
        let st = self.state();
        if !st.running || !st.paused {
            return Err(AppError::InvalidInput("no paused print".into()));
        }
        match st.kind {
            Some(PrintKind::Stream) => {
                let lines = self.config.settings.resume_lines();
                self.send_lines(&lines).await?;
                self.update(|s| s.paused = false);
                if let Some(ctl) = self.stream.lock().await.as_ref() {
                    let _ = ctl.pause.send(false);
                }
                Ok(())
            }
            Some(PrintKind::Sd) => {
                self.send_lines(&["M24".into()]).await?;
                self.update(|s| s.paused = false);
                Ok(())
            }
            None => Ok(()),
        }
    }

    async fn cancel(&self) -> Result<(), AppError> {
        let st = self.state();
        if !st.running {
            return Err(AppError::InvalidInput("no print is running".into()));
        }
        match st.kind {
            Some(PrintKind::Stream) => {
                // The stream task stops after the line in flight and sends the
                // cancel G-code itself (so nothing of the file follows it).
                self.update(|s| s.cancelling = true);
                if let Some(ctl) = self.stream.lock().await.as_ref() {
                    ctl.cancel.store(true, Ordering::SeqCst);
                    let _ = ctl.pause.send(false);
                }
                Ok(())
            }
            Some(PrintKind::Sd) => {
                // M524 aborts the SD print; then the cancel G-code (heaters, park).
                let mut lines = vec!["M524".to_owned()];
                lines.extend(self.config.settings.cancel_lines());
                self.send_lines(&lines).await?;
                self.update(|s| s.end(PrintEnd::Cancelled, None, false));
                Ok(())
            }
            None => Ok(()),
        }
    }

    async fn start_sd(&self, path: &str) -> Result<(), AppError> {
        if self.state().running {
            return Err(AppError::InvalidInput(
                "the printer is already printing".into(),
            ));
        }
        let path = path.trim().trim_start_matches('/');
        let link = self.link().await?;
        let lines = link.cmd(&format!("M23 /{path}")).await?;
        if let Some(SdReport::OpenFailed(f)) = lines.iter().find_map(|l| parse_sd(l)) {
            return Err(AppError::NotFound(format!("SD card: can't open {f}")));
        }
        let size = lines.iter().find_map(|l| match parse_sd(l) {
            Some(SdReport::Opened { size, .. }) => size,
            _ => None,
        });
        self.update(|s| {
            s.begin(PrintKind::Sd, Some(path.to_owned()));
            s.sd_total = size.unwrap_or(0);
        });
        link.cmd("M24").await?;
        info!(printer_id = self.config.printer_id, file = %path, "marlin: SD print started");
        self.publish(true).await;
        Ok(())
    }
}

pub struct MarlinDriver {
    shared: Arc<Shared>,
    shutdown_tx: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    files: Arc<super::marlin_files::MarlinFiles>,
}

impl MarlinDriver {
    pub fn new(config: MarlinConfig, bus_tx: Arc<broadcast::Sender<ServerEvent>>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        let shared = Arc::new(Shared {
            config,
            bus_tx,
            st: std::sync::Mutex::new(MarlinState::default()),
            link: RwLock::new(None),
            fw: std::sync::Mutex::new(FirmwareInfo::default()),
            caps: RwLock::new(None),
            stream: Mutex::new(None),
            staged: Mutex::new(HashMap::new()),
            last_published: Mutex::new(None),
        });
        let files = Arc::new(super::marlin_files::MarlinFiles::new(Arc::clone(&shared)));
        Self {
            shared,
            shutdown_tx,
            task: Mutex::new(None),
            files,
        }
    }
}

#[async_trait]
impl PrinterDriver for MarlinDriver {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        let shared = Arc::clone(&self.shared);
        let shutdown = self.shutdown_tx.subscribe();
        *self.task.lock().await = Some(tokio::spawn(shared.run(shutdown)));
        // The first connection and M115, if the printer answers quickly.
        for _ in 0..15 {
            if self.shared.caps.read().await.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Ok(self.probe_capabilities().await?)
    }

    async fn disconnect(&self) -> Result<(), AppError> {
        let _ = self.shutdown_tx.send(true);
        if let Some(h) = self.task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), h).await;
        }
        Ok(())
    }

    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(self
            .shared
            .caps
            .read()
            .await
            .clone()
            .unwrap_or_else(|| caps_from(&FirmwareInfo::default(), &self.shared.config.settings)))
    }

    async fn send_command(&self, cmd: PrinterCommand) -> Result<(), AppError> {
        match cmd {
            PrinterCommand::Pause => return self.shared.pause().await,
            PrinterCommand::Resume => return self.shared.resume().await,
            PrinterCommand::Cancel => return self.shared.cancel().await,
            _ => {}
        }
        if moves_machine(&cmd) && self.shared.state().running {
            return Err(AppError::InvalidInput(
                "the printer is printing; jog, home and extrude wait until it is done".into(),
            ));
        }
        let Some(lines) = command_gcode(&cmd) else {
            return Err(AppError::NotImplemented(
                "Marlin has no macros or light control over G-code".into(),
            ));
        };
        let lines = lines?;
        self.shared.send_lines(&lines).await?;
        self.shared.publish(true).await;
        Ok(())
    }

    async fn list_files(&self, path: Option<&str>) -> Result<Vec<PrinterFile>, AppError> {
        Ok(self
            .files
            .list_dir(path.unwrap_or(""))
            .await?
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| PrinterFile {
                path: e.path,
                size: Some(e.size),
                modified: None,
            })
            .collect())
    }

    async fn upload_file(&self, path: &str, data: Vec<u8>) -> Result<(), AppError> {
        self.files.upload_bytes(path, data).await
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        self.files.delete_file(path).await
    }

    async fn start_print(&self, path: &str) -> Result<(), AppError> {
        if let Some(name) = path.strip_prefix(STREAM_PREFIX) {
            let data = self
                .shared
                .staged
                .lock()
                .await
                .remove(name)
                .ok_or_else(|| {
                    AppError::NotFound(format!("{name} is not staged for streaming; send it again"))
                })?;
            return self.shared.start_stream(name, data).await;
        }
        self.shared.start_sd(path).await
    }

    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(self.shared.state().to_status())
    }

    async fn set_active_spool(&self, _tool: u32, _spool_id: Option<i64>) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "Marlin knows nothing about spools; the spool is assigned in Foreman".into(),
        ))
    }

    fn storage(&self) -> Option<Arc<dyn PrinterStorage>> {
        Some(self.files.clone())
    }
}

/// The Test button: connect, `M115`, and whether there is an SD card.
pub async fn probe(host: &str, port: u16) -> Result<(FirmwareInfo, Option<bool>), AppError> {
    let addr = format!("{host}:{port}");
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| AppError::Driver(format!("{addr}: no answer (timed out)")))?
        .map_err(|e| AppError::Driver(format!("{addr}: {e}")))?;
    let _ = stream.set_nodelay(true);
    let (link, task) = marlin_link::spawn(stream, BOOT_GRACE, |_: &str| {});
    let out = async {
        let lines = link
            .cmd_with("M115", Duration::from_secs(8))
            .await
            .map_err(|e| AppError::Driver(format!("{addr} answered no M115: {e}")))?;
        let fw = FirmwareInfo::from_lines(lines.iter().map(String::as_str));
        let media = if fw.cap("SDCARD") {
            match link.cmd_with("M20", Duration::from_secs(8)).await {
                Ok(l) => Some(
                    !l.iter()
                        .any(|l| matches!(parse_sd(l), Some(SdReport::NoMedia))),
                ),
                Err(_) => None,
            }
        } else {
            None
        };
        Ok((fw, media))
    }
    .await;
    task.abort();
    out
}

#[cfg(test)]
#[path = "marlin_tests.rs"]
mod tests;
