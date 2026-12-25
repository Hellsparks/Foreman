//! PrusaLink driver (Prusa firmware: MK4/MK4S, MK3.9/MK3.5, XL, MINI, CORE One).
//!
//! PrusaLink has no push API: the driver polls `GET /api/v1/status` every
//! [`POLL`] and reads `GET /api/v1/job` when a new job appears (file, per-tool
//! filament estimate from the file's metadata). Login is HTTP Digest (or an API key);
//! see [`super::prusalink_http`].
//!
//! States (`printer.state`): IDLE / READY → idle; BUSY → idle without a job, printing
//! with one; PRINTING; PAUSED; ATTENTION (runout, MMU, a dialog on the printer that
//! the API can't answer) → `waiting_at_printer`, paused during a print, idle without; FINISHED / STOPPED → idle with the end
//! (complete / cancelled) as the printer reports it; ERROR → error.
//! A print that is gone without FINISHED/STOPPED (the printer restarted, someone
//! cleared the screen between polls) ends as a guess: complete at 100 %, else
//! cancelled, marked guessed, so the job's outcome is recorded as unknown.
//!
//! [`LOST_AFTER`] failed polls in a row → offline; polling goes on with backoff and
//! the first answer re-syncs (capabilities re-read, the running print matched by job id).
//!
//! PrusaLink's API has no G-code console, jog, temperatures, fans, macros or camera
//! (the v1 spec has none, the printer answers `/api/v1/cameras` with 404). A printer
//! paired with Foreman Connect ([`super::prusa_connect`]: Foreman is its Connect
//! server) takes G-code and dialog answers that way, and pushes live temperatures
//! that are laid over the poll ([`with_connect`]). Unpaired, those are refused.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::{
    driver::{PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile},
    drivers::{
        marlin::{command_gcode, moves_machine},
        prusa_connect::{dialog_action, ConnectHub, ConnectView},
        prusalink_files::{storage_relative, PrusaLinkFiles},
        prusalink_http::{Body, PrusaAuth, PrusaHttp},
    },
    error::AppError,
    events::{
        ConnectionEvent, ConnectionEventKind, Motion, PrintEnd, PrinterState, PrinterStatus,
        ServerEvent, TempReading,
    },
    storage::PrinterStorage,
};

/// Status poll interval (PrusaLink has no push API).
pub const POLL: Duration = Duration::from_secs(2);
/// Failed polls in a row before the printer counts as offline.
pub const LOST_AFTER: u32 = 3;
/// How often capabilities are re-read while connected.
const CAPS_REFRESH: Duration = Duration::from_secs(60);
/// How often the loaded filament (`/api/printer`) is re-read.
const MATERIAL_REFRESH: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
struct MaterialPoll {
    at: Option<Instant>,
    unsupported: bool,
}

#[derive(Debug, Clone)]
pub struct PrusaLinkConfig {
    pub printer_id: i64,
    /// `http://host[:port]`
    pub url: String,
    pub auth: PrusaAuth,
}

// ---------------------------------------------------------------------------
// Printer models (pure)
// ---------------------------------------------------------------------------

/// What Foreman knows about a Prusa model: name, bed (x, y) mm, enclosure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelFacts {
    pub name: &'static str,
    pub bed: Option<(f64, f64)>,
    pub enclosed: Option<bool>,
}

/// `/api/version` `printer` ("type.version.subversion", Prusa-Firmware-Buddy
/// `printer_model_data.hpp`) → model. PrusaLink reports no bed size: it comes from
/// this table (Prusa's published print areas), None where not known.
pub fn model_facts(code: &str) -> Option<ModelFacts> {
    let m = |name, bed: Option<(f64, f64)>, enclosed| ModelFacts {
        name,
        bed,
        enclosed,
    };
    let mk = Some((250.0, 210.0));
    Some(match code.trim() {
        "1.3.0" => m("MK3", mk, Some(false)),
        "1.3.1" => m("MK3S", mk, Some(false)),
        "1.3.5" => m("MK3.5", mk, Some(false)),
        "1.3.6" => m("MK3.5S", mk, Some(false)),
        "1.3.9" => m("MK3.9", mk, Some(false)),
        "1.3.10" => m("MK3.9S", mk, Some(false)),
        "1.4.0" => m("MK4", mk, Some(false)),
        "1.4.1" => m("MK4S", mk, Some(false)),
        "2.1.0" => m("MINI", Some((180.0, 180.0)), Some(false)),
        "3.1.0" | "5.1.0" => m("XL", Some((360.0, 360.0)), Some(false)),
        "3.1.1" => m("XL+", Some((360.0, 360.0)), Some(false)),
        "4.1.0" => m("iX", None, None),
        "7.1.0" | "7.2.0" => m("CORE One", Some((250.0, 220.0)), Some(true)),
        "7.10.0" => m("CORE One INDX", None, Some(true)),
        "8.1.0" => m("CORE One L", None, Some(true)),
        "8.10.0" => m("CORE One L INDX", None, Some(true)),
        _ => return None,
    })
}

/// Filament slots the printer reports: an MMU (5 slots) or the tools / slots in
/// `printer.slot` of the status, when the firmware sends it. 1 otherwise.
pub fn slot_count(info: &Value, status: Option<&Value>) -> u32 {
    let reported = status
        .and_then(|s| s.pointer("/printer/slot/slots"))
        .and_then(|s| {
            s.as_object()
                .map(|o| o.len())
                .or_else(|| s.as_array().map(Vec::len))
        })
        .filter(|n| *n > 0);
    if let Some(n) = reported {
        return n as u32;
    }
    if info.get("mmu").and_then(Value::as_bool) == Some(true) {
        return 5;
    }
    1
}

/// Capabilities from `/api/version`, `/api/v1/info` and a status.
pub fn caps_from(version: &Value, info: &Value, status: Option<&Value>) -> PrinterCapabilities {
    let facts = version
        .get("printer")
        .and_then(Value::as_str)
        .and_then(model_facts);
    let s = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    PrinterCapabilities {
        bed_size: facts.and_then(|f| f.bed),
        extruder_count: slot_count(info, status),
        firmware_version: s(version, "firmware"),
        hostname: s(info, "hostname").or_else(|| s(version, "hostname")),
        nozzle_diameter: info
            .get("nozzle_diameter")
            .or_else(|| version.get("nozzle_diameter"))
            .and_then(Value::as_f64),
        printer_model: facts.map(|f| f.name.to_owned()),
        enclosed: facts.and_then(|f| f.enclosed),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// State mapping (pure)
// ---------------------------------------------------------------------------

/// PrusaLink's `printer.state` → Foreman's. `has_job`: the status names a job.
pub fn map_state(state: &str, has_job: bool) -> PrinterState {
    match state.to_ascii_uppercase().as_str() {
        "PRINTING" => PrinterState::Printing,
        "PAUSED" => PrinterState::Paused,
        "BUSY" if has_job => PrinterState::Printing,
        // A dialog on the printer's screen: the print holds (paused); without one
        // the printer is idle but waiting (`waiting_at_printer`), not in error.
        "ATTENTION" if has_job => PrinterState::Paused,
        "ERROR" => PrinterState::Error,
        "IDLE" | "READY" | "BUSY" | "FINISHED" | "STOPPED" | "ATTENTION" => PrinterState::Idle,
        _ => PrinterState::Offline,
    }
}

/// How a print ended, as the printer reports it.
pub fn reported_end(state: &str) -> Option<PrintEnd> {
    match state.to_ascii_uppercase().as_str() {
        "FINISHED" => Some(PrintEnd::Complete),
        "STOPPED" => Some(PrintEnd::Cancelled),
        "ERROR" => Some(PrintEnd::Error),
        _ => None,
    }
}

/// The file of a `/api/v1/job` answer, relative to the storage root, long name.
pub fn job_file(job: &Value) -> Option<String> {
    let f = job.get("file")?;
    let s = |k: &str| {
        f.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    };
    let full = if let Some(dp) = s("display_path") {
        dp.to_owned()
    } else {
        let name = s("display_name").or_else(|| s("name"))?;
        // `path` is the folder on newer firmware, the file on older.
        match s("path") {
            Some(p) if p.ends_with(name) || s("name").is_some_and(|n| p.ends_with(n)) => {
                let parent = p.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
                format!("{parent}/{name}")
            }
            Some(p) => format!("{}/{name}", p.trim_end_matches('/')),
            None => name.to_owned(),
        }
    };
    let rel = storage_relative(&full);
    (!rel.is_empty()).then_some(rel)
}

/// A number or a list of numbers, as in PrusaSlicer metadata (`"1.5, 2"` too).
fn numbers(v: &Value) -> Vec<f64> {
    match v {
        Value::Number(n) => n.as_f64().into_iter().collect(),
        Value::Array(a) => a.iter().flat_map(numbers).collect(),
        Value::String(s) => s
            .split(',')
            .filter_map(|p| p.trim().parse::<f64>().ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// Per-tool filament estimate, mm, from a file's `meta` (`filament used [mm] per
/// tool`, else `filament used [mm]` for one tool). Empty when the file has none.
pub fn tool_estimates(meta: &Value) -> Vec<f64> {
    let per_tool = meta
        .get("filament used [mm] per tool")
        .map(numbers)
        .unwrap_or_default();
    if per_tool.iter().any(|mm| *mm > 0.0) {
        return per_tool;
    }
    meta.get("filament used [mm]")
        .map(numbers)
        .unwrap_or_default()
        .into_iter()
        .filter(|mm| *mm > 0.0)
        .take(1)
        .collect()
}

fn temp(actual: Option<f64>, target: Option<f64>) -> Option<TempReading> {
    Some(TempReading {
        actual: actual?,
        target: target.unwrap_or(0.0),
    })
}

/// What the driver knows, merged from polls.
#[derive(Debug, Clone, Default)]
pub struct PrusaState {
    /// Had an answer since the last connection loss.
    pub synced: bool,
    /// `printer.state` as reported.
    pub state: String,
    pub nozzle: Option<TempReading>,
    pub bed: Option<TempReading>,
    /// `axis_x/y/z` of the last status answer (X and Y are left out while printing).
    pub axis: [Option<f64>; 3],
    /// When a poll last brought temperatures (see [`with_connect`]).
    pub temps_at: Option<Instant>,
    /// Filament the printer says is loaded (`GET /api/printer` `telemetry.material`;
    /// `""` for `---`, none loaded). v1 status doesn't carry it.
    pub material: Option<String>,
    pub job_id: Option<i64>,
    /// The job the file details were read for.
    pub job_read: Option<i64>,
    pub filename: Option<String>,
    pub progress: Option<f64>,
    pub print_time: Option<f64>,
    pub time_left: Option<f64>,
    pub tool_estimates_mm: Vec<f64>,
    pub print_end: Option<PrintEnd>,
    pub end_guessed: bool,
    pub print_message: Option<String>,
    /// The printer's own message (`status_printer.message`).
    pub printer_message: Option<String>,
    /// The last known state was a print (printing / paused).
    pub running: bool,
}

impl PrusaState {
    /// Merge a legacy `/api/printer` answer: only the loaded filament is read
    /// (`"---"` = none loaded).
    pub fn apply_printer(&mut self, v: &Value) {
        if let Some(m) = v.pointer("/telemetry/material").and_then(Value::as_str) {
            let m = m.trim();
            self.material = Some(if m.chars().all(|c| c == '-') {
                String::new()
            } else {
                m.to_owned()
            });
        }
    }

    /// Merge a `/api/v1/status` answer.
    pub fn apply_status(&mut self, v: &Value) {
        self.synced = true;
        let p = v.get("printer").unwrap_or(&Value::Null);
        let f = |k: &str| p.get(k).and_then(Value::as_f64);
        self.state = p
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let (nozzle, bed) = (
            temp(f("temp_nozzle"), f("target_nozzle")),
            temp(f("temp_bed"), f("target_bed")),
        );
        if nozzle.is_some() || bed.is_some() {
            self.temps_at = Some(Instant::now());
        }
        self.nozzle = nozzle.or(self.nozzle.take());
        self.bed = bed.or(self.bed.take());
        self.axis = [f("axis_x"), f("axis_y"), f("axis_z")];
        self.printer_message = p
            .pointer("/status_printer/message")
            .and_then(Value::as_str)
            .filter(|m| !m.trim().is_empty())
            .map(str::to_owned);
        let job = v.get("job").filter(|j| j.is_object());
        let job_id = job.and_then(|j| j.get("id")).and_then(Value::as_i64);
        if let Some(j) = job {
            if job_id.is_some() && job_id != self.job_id {
                // A new job: its file and estimate are read with /api/v1/job.
                self.filename = None;
                self.tool_estimates_mm.clear();
                self.progress = None;
            }
            self.job_id = job_id.or(self.job_id);
            if let Some(pc) = j.get("progress").and_then(Value::as_f64) {
                self.progress = Some((pc / 100.0).clamp(0.0, 1.0));
            }
            self.print_time = j.get("time_printing").and_then(Value::as_f64);
            self.time_left = j.get("time_remaining").and_then(Value::as_f64);
        }
        self.settle(job.is_some());
    }

    /// Merge a `/api/v1/job` answer (file and its filament estimate).
    pub fn apply_job(&mut self, job: &Value) {
        let id = job.get("id").and_then(Value::as_i64);
        if id.is_some() && self.job_id.is_some() && id != self.job_id {
            return; // an answer for a job that is no longer current
        }
        self.job_read = id.or(self.job_id);
        if let Some(f) = job_file(job) {
            self.filename = Some(f);
        }
        if let Some(meta) = job.pointer("/file/meta") {
            let est = tool_estimates(meta);
            if !est.is_empty() {
                self.tool_estimates_mm = est;
            }
        }
    }

    /// Track the print across polls: start, reported end, or a guessed end.
    fn settle(&mut self, has_job: bool) {
        match map_state(&self.state, has_job) {
            PrinterState::Printing | PrinterState::Paused => {
                if !self.running {
                    self.print_end = None;
                    self.end_guessed = false;
                    self.print_message = None;
                }
                self.running = true;
            }
            _ => {
                if let Some(end) = reported_end(&self.state) {
                    if self.running || self.print_end.is_none() || self.end_guessed {
                        self.print_end = Some(end);
                        self.end_guessed = false;
                        if end == PrintEnd::Error {
                            self.print_message = self
                                .printer_message
                                .clone()
                                .or_else(|| Some("PrusaLink: the printer reports an error".into()));
                        }
                    }
                    self.running = false;
                } else if self.running {
                    // Gone without FINISHED / STOPPED (restart, screen cleared).
                    let done = self.progress.is_some_and(|p| p >= 0.999);
                    self.print_end = Some(if done {
                        PrintEnd::Complete
                    } else {
                        PrintEnd::Cancelled
                    });
                    self.end_guessed = true;
                    self.running = false;
                }
            }
        }
    }

    /// Whether the job's file details still need reading.
    pub fn needs_job(&self) -> bool {
        self.synced && self.job_id.is_some() && self.job_read != self.job_id
    }

    pub fn to_status(&self) -> PrinterStatus {
        let state = if self.synced {
            map_state(&self.state, self.job_id.is_some() && self.running)
        } else {
            PrinterState::Offline
        };
        let message = match self.state.as_str() {
            _ if !self.synced => None,
            "ATTENTION" => Some(
                self.printer_message
                    .clone()
                    .unwrap_or_else(|| "Waiting for an answer on the printer's screen".into()),
            ),
            "BUSY" if state == PrinterState::Idle => Some("Busy".into()),
            "ERROR" => self
                .printer_message
                .clone()
                .or_else(|| Some("Error".into())),
            _ => None,
        };
        PrinterStatus {
            state,
            nozzle: self.nozzle.clone(),
            bed: self.bed.clone(),
            progress: self.progress,
            filename: self.filename.clone(),
            print_duration: self.print_time,
            display_message: message,
            layer: None,
            total_layers: None,
            remaining_time: self.time_left.map(|t| t.max(0.0) as u32),
            fans: None,
            ams_trays: Vec::new(),
            tray_identity: Vec::new(),
            hms_codes: Vec::new(),
            print_end: self.print_end,
            print_message: self.print_message.clone(),
            filament_used_mm: None,
            tool_estimates_mm: self.tool_estimates_mm.clone(),
            print_end_guessed: self.end_guessed,
            waiting_at_printer: self.synced && self.state == "ATTENTION",
            filament_runout: None,
            tool_used_mm: Vec::new(),
            tool_progress: Vec::new(),
            streamed_by_foreman: false,
            dialog: None,
            printer_material: self.material.clone(),
            gcode: None,
            // PrusaLink doesn't say what is homed.
            machine: None,
            motion: (self.synced && self.axis.iter().any(Option::is_some)).then(|| {
                Box::new(Motion {
                    position: self.axis,
                    absolute: None,
                    homed: None,
                })
            }),
        }
    }

    /// Connection lost: offline, but remember a running print (matched by job id
    /// when the printer answers again, or ended as a guess if it is gone).
    pub fn lost(&mut self) {
        self.synced = false;
    }
}

/// The polled status with what the printer pushes over Foreman Connect laid on top:
/// its temperatures, when they came in after the poll's (the printer sends full
/// telemetry only now and then: an older Connect reading would hide a newer
/// target, e.g. a bed set back to 0), and the dialog on its screen, which Foreman
/// can then answer. Print tracking stays with the PrusaLink poll.
/// `polled_temps_at`: when the poll last brought temperatures.
pub fn with_connect(
    mut status: PrinterStatus,
    view: &ConnectView,
    polled_temps_at: Option<Instant>,
) -> PrinterStatus {
    if status.state == PrinterState::Offline {
        return status;
    }
    let newer = match (view.temps_at, polled_temps_at) {
        (Some(pushed), Some(polled)) => pushed > polled,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if newer {
        if view.nozzle.is_some() {
            status.nozzle = view.nozzle.clone();
        }
        if view.bed.is_some() {
            status.bed = view.bed.clone();
        }
    }
    if let Some(d) = view.dialog.as_ref().filter(|d| !d.buttons.is_empty()) {
        status.display_message = Some(d.summary());
        status.waiting_at_printer = true;
        status.dialog = Some(Box::new(d.clone()));
    }
    status
}

/// The REST call for a command, given the current job id: `(method, path)`, or
/// None when PrusaLink's API can't do it.
pub fn command_request(
    cmd: &PrinterCommand,
    job_id: Option<i64>,
) -> Option<Result<(reqwest::Method, String), AppError>> {
    let job = || {
        job_id.ok_or_else(|| AppError::InvalidInput("no print is running on this printer".into()))
    };
    Some(match cmd {
        PrinterCommand::Pause => {
            job().map(|id| (reqwest::Method::PUT, format!("/api/v1/job/{id}/pause")))
        }
        PrinterCommand::Resume => {
            job().map(|id| (reqwest::Method::PUT, format!("/api/v1/job/{id}/resume")))
        }
        PrinterCommand::Cancel => {
            job().map(|id| (reqwest::Method::DELETE, format!("/api/v1/job/{id}")))
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------

struct Shared {
    config: PrusaLinkConfig,
    http: Arc<PrusaHttp>,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    state: RwLock<PrusaState>,
    caps: RwLock<Option<PrinterCapabilities>>,
    last_published: Mutex<Option<String>>,
    /// When `/api/printer` (loaded filament) was last read, and whether it exists.
    material_poll: Mutex<MaterialPoll>,
    /// Foreman Connect: live telemetry and G-code when the printer is paired.
    connect: Arc<ConnectHub>,
}

pub struct PrusaLinkDriver {
    shared: Arc<Shared>,
    shutdown_tx: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    files: Arc<PrusaLinkFiles>,
}

impl Shared {
    async fn read_caps(&self, status: Option<&Value>) -> Result<PrinterCapabilities, AppError> {
        let version = self
            .http
            .get_json("/api/version")
            .await?
            .unwrap_or(Value::Null);
        let info = self
            .http
            .get_json("/api/v1/info")
            .await
            .ok()
            .flatten()
            .unwrap_or(Value::Null);
        Ok(caps_from(&version, &info, status))
    }

    async fn refresh_caps(&self, status: Option<&Value>) {
        match self.read_caps(status).await {
            Ok(c) => *self.caps.write().await = Some(c),
            Err(e) => warn!(printer_id = self.config.printer_id, "prusalink caps: {e}"),
        }
    }

    async fn status(&self) -> PrinterStatus {
        let (status, polled_temps_at) = {
            let s = self.state.read().await;
            (s.to_status(), s.temps_at)
        };
        match self.connect.view(self.config.printer_id) {
            Some(view) => with_connect(status, &view, polled_temps_at),
            None => status,
        }
    }

    async fn publish(&self) {
        let status = self.status().await;
        let key = serde_json::to_string(&status).unwrap_or_default();
        let mut last = self.last_published.lock().await;
        if last.as_deref() == Some(key.as_str()) {
            return;
        }
        *last = Some(key);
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

    /// One poll: status, and the job's details when a new job appeared.
    async fn poll(&self) -> Result<Value, AppError> {
        let status = self
            .http
            .get_json("/api/v1/status")
            .await?
            .ok_or_else(|| AppError::Driver("PrusaLink sent an empty status".into()))?;
        let needs_job = {
            let mut s = self.state.write().await;
            s.apply_status(&status);
            s.needs_job()
        };
        if needs_job {
            match self.http.get_json("/api/v1/job").await {
                Ok(Some(job)) => {
                    let mut s = self.state.write().await;
                    s.apply_job(&job);
                    debug!(
                        printer_id = self.config.printer_id,
                        file = ?s.filename,
                        est = ?s.tool_estimates_mm,
                        "prusalink: job read"
                    );
                }
                Ok(None) => {}
                Err(e) => debug!(printer_id = self.config.printer_id, "prusalink job: {e}"),
            }
        }
        self.poll_material().await;
        Ok(status)
    }

    /// The loaded filament, from the legacy `/api/printer` (v1 has no such field):
    /// every [`MATERIAL_REFRESH`], and never again once the printer doesn't answer
    /// it (a firmware without the legacy API).
    async fn poll_material(&self) {
        {
            let mut m = self.material_poll.lock().await;
            if m.unsupported || m.at.is_some_and(|t| t.elapsed() < MATERIAL_REFRESH) {
                return;
            }
            m.at = Some(Instant::now());
        }
        match self.http.get_json("/api/printer").await {
            Ok(Some(v)) => self.state.write().await.apply_printer(&v),
            // Not there at all: stop asking. Any other failure: next time.
            Ok(None) | Err(AppError::NotFound(_)) => {
                debug!(
                    printer_id = self.config.printer_id,
                    "prusalink: no /api/printer, loaded filament unknown"
                );
                self.material_poll.lock().await.unsupported = true;
            }
            Err(e) => debug!(
                printer_id = self.config.printer_id,
                "prusalink /api/printer: {e}"
            ),
        }
    }

    async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        let id = self.config.printer_id;
        let mut pushed = self.connect.subscribe();
        let mut fails = 0u32;
        let mut online = false;
        let mut caps_at: Option<Instant> = None;
        let mut wait = POLL;
        loop {
            match self.poll().await {
                Ok(status) => {
                    fails = 0;
                    wait = POLL;
                    if !online {
                        online = true;
                        info!(printer_id = id, "prusalink: connected");
                        self.refresh_caps(Some(&status)).await;
                        caps_at = Some(Instant::now());
                        self.connection(ConnectionEventKind::Online);
                    } else if caps_at.is_none_or(|t| t.elapsed() >= CAPS_REFRESH) {
                        self.refresh_caps(Some(&status)).await;
                        caps_at = Some(Instant::now());
                    }
                }
                Err(e) => {
                    fails += 1;
                    debug!(printer_id = id, fails, "prusalink poll: {e}");
                    if fails >= LOST_AFTER {
                        if online || fails == LOST_AFTER {
                            warn!(printer_id = id, "prusalink: connection lost: {e}");
                            self.connection(ConnectionEventKind::Offline);
                        }
                        online = false;
                        self.state.write().await.lost();
                        // Back off while the printer is away (restart, switched off).
                        wait = (wait * 2).min(Duration::from_secs(15));
                    }
                }
            }
            self.publish().await;
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            // Between polls, what the printer pushes over Foreman Connect goes out at once.
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    _ = shutdown.changed() => return,
                    r = pushed.recv() => match r {
                        Ok(p) if p != id => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            (&mut sleep).await;
                            break;
                        }
                        _ => self.publish().await,
                    },
                }
            }
            if *shutdown.borrow() {
                break;
            }
        }
    }
}

/// Without a Connect link: what PrusaLink alone can't do.
const NEEDS_CONNECT: &str = "PrusaLink's API only pauses, resumes and cancels prints: \
     pair the printer with Foreman Connect (Settings > Printers) for G-code, jog, \
     temperatures and dialogs";

impl PrusaLinkDriver {
    /// G-code and dialog answers, over Foreman Connect.
    async fn connect_command(&self, cmd: PrinterCommand, printing: bool) -> Result<(), AppError> {
        let id = self.shared.config.printer_id;
        let hub = &self.shared.connect;
        if !hub.is_live(id) {
            return Err(AppError::NotImplemented(NEEDS_CONNECT.into()));
        }
        if let PrinterCommand::DialogAction { dialog_id, button } = &cmd {
            hub.execute(id, dialog_action(*dialog_id, button)).await?;
            self.shared.publish().await;
            return Ok(());
        }
        if printing && moves_machine(&cmd) {
            return Err(AppError::InvalidInput(
                "a print is running: the toolhead can't be moved now".into(),
            ));
        }
        let lines = match command_gcode(&cmd) {
            Some(lines) => lines?,
            None => {
                return Err(AppError::NotImplemented(
                    "this command has no G-code on a Prusa printer".into(),
                ))
            }
        };
        hub.gcode(id, &lines).await
    }

    pub fn new(
        config: PrusaLinkConfig,
        bus_tx: Arc<broadcast::Sender<ServerEvent>>,
        connect: Arc<ConnectHub>,
    ) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        let http = Arc::new(PrusaHttp::new(&config.url, config.auth.clone()));
        let files = Arc::new(PrusaLinkFiles::new(Arc::clone(&http)));
        Self {
            shared: Arc::new(Shared {
                config,
                http,
                bus_tx,
                state: RwLock::new(PrusaState::default()),
                caps: RwLock::new(None),
                last_published: Mutex::new(None),
                material_poll: Mutex::new(MaterialPoll::default()),
                connect,
            }),
            shutdown_tx,
            task: Mutex::new(None),
            files,
        }
    }
}

#[async_trait]
impl PrinterDriver for PrusaLinkDriver {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        let shared = Arc::clone(&self.shared);
        let shutdown = self.shutdown_tx.subscribe();
        *self.task.lock().await = Some(tokio::spawn(async move { shared.run(shutdown).await }));
        // The first poll and capability read, if the printer answers quickly.
        for _ in 0..10 {
            if self.shared.caps.read().await.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Ok(self.shared.caps.read().await.clone().unwrap_or_default())
    }

    async fn disconnect(&self) -> Result<(), AppError> {
        let _ = self.shutdown_tx.send(true);
        if let Some(h) = self.task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), h).await;
        }
        Ok(())
    }

    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(self.shared.caps.read().await.clone().unwrap_or_default())
    }

    async fn send_command(&self, cmd: PrinterCommand) -> Result<(), AppError> {
        // Only the running print: an ended job's id is kept for display only.
        let job_id = {
            let s = self.shared.state.read().await;
            s.job_id.filter(|_| s.running)
        };
        let Some(req) = command_request(&cmd, job_id) else {
            return self.connect_command(cmd, job_id.is_some()).await;
        };
        let (method, path) = req?;
        self.shared
            .http
            .call(method, &path, Body::Empty, &[], Duration::from_secs(30))
            .await?;
        // Show the change at once rather than on the next poll.
        if let Ok(status) = self.shared.poll().await {
            debug!(printer_id = self.shared.config.printer_id, state = ?status.pointer("/printer/state"), "prusalink: after command");
        }
        self.shared.publish().await;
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
                modified: Some(e.modified),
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
        self.files.print(path).await
    }

    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(self.shared.status().await)
    }

    async fn set_active_spool(&self, _tool: u32, _spool_id: Option<i64>) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "PrusaLink knows nothing about spools; the spool is assigned in Foreman".into(),
        ))
    }

    fn storage(&self) -> Option<Arc<dyn PrinterStorage>> {
        Some(self.files.clone())
    }
}

#[cfg(test)]
#[path = "prusalink_tests.rs"]
mod tests;
