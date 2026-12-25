//! OctoPrint driver (REST + push websocket).
//!
//! Live status comes over OctoPrint's push API (`/sockjs/websocket`, raw SockJS
//! websocket): after a passive login (`POST /api/login {passive: true}` with the
//! API key) the socket is authenticated with `{"auth": "<name>:<session>"}` and then
//! receives `current` (state, temperatures, job, progress) about twice a second and
//! `event` messages (PrintStarted, PrintDone, PrintFailed, PrintCancelled, …).
//! A dropped socket reconnects with backoff and re-syncs from the `history` message
//! OctoPrint sends first. A printer whose serial link is closed gets one
//! `POST /api/connection {command: connect}` at most every 30 s.
//!
//! The end of a print: OctoPrint can report "Operational" a moment before the end
//! event, so the driver keeps reporting the print as running until PrintDone /
//! PrintFailed / PrintCancelled arrives, or [`END_GRACE`] passes. Then it guesses
//! (complete at 100 %, else cancelled) and marks the end as guessed.
//!
//! Capabilities: bed size, extruders, nozzle and heated bed from the active printer
//! profile; webcams only when a configured snapshot really returns an image; spool
//! plugins (OctoPrint-Spoolman, SpoolManager, FilamentManager) from the plugin
//! manager and their settings.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::{
    driver::{PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile, WebcamInfo},
    drivers::octoprint_files::{check, http_err, OctoPrintFiles},
    error::AppError,
    events::{
        ConnectionEvent, ConnectionEventKind, PrintEnd, PrinterState, PrinterStatus, ServerEvent,
        TempReading,
    },
    host_spool::{HostSpoolPlugin, HostSpoolPluginKind, ToolSpool},
    storage::PrinterStorage,
};

/// How long a print that went idle may wait for its end event.
pub const END_GRACE: Duration = Duration::from_secs(10);
/// How often capabilities (profile, plugins, webcams) are re-read while connected.
const CAPS_REFRESH: Duration = Duration::from_secs(30);
/// Least time between serial connect attempts.
const SERIAL_RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct OctoPrintConfig {
    pub printer_id: i64,
    /// `http://host[:port][/prefix]`
    pub url: String,
    pub api_key: Option<String>,
}

// ---------------------------------------------------------------------------
// State mapping (pure)
// ---------------------------------------------------------------------------

/// `state.flags` of `/api/printer` and the push `current` message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub operational: bool,
    pub printing: bool,
    pub paused: bool,
    pub pausing: bool,
    pub resuming: bool,
    pub cancelling: bool,
    pub finishing: bool,
    pub error: bool,
    pub closed_or_error: bool,
}

impl Flags {
    pub fn parse(v: &Value) -> Self {
        let f = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Self {
            operational: f("operational"),
            printing: f("printing"),
            paused: f("paused"),
            pausing: f("pausing"),
            resuming: f("resuming"),
            cancelling: f("cancelling"),
            finishing: f("finishing"),
            error: f("error"),
            closed_or_error: f("closedOrError"),
        }
    }
}

/// OctoPrint's state → Foreman's. A closed serial link is Offline (nothing can
/// print), an error is Error, cancelling / finishing still count as printing.
pub fn map_state(flags: Flags) -> PrinterState {
    if flags.error {
        PrinterState::Error
    } else if flags.paused || flags.pausing {
        PrinterState::Paused
    } else if flags.printing || flags.resuming || flags.cancelling || flags.finishing {
        PrinterState::Printing
    } else if flags.operational && !flags.closed_or_error {
        PrinterState::Idle
    } else {
        PrinterState::Offline
    }
}

/// What the driver knows, merged from push messages.
#[derive(Debug, Clone, Default)]
pub struct OctoState {
    pub flags: Flags,
    pub state_text: String,
    pub nozzle: Option<TempReading>,
    pub bed: Option<TempReading>,
    pub filename: Option<String>,
    pub progress: Option<f64>,
    pub print_time: Option<f64>,
    pub time_left: Option<f64>,
    pub tool_estimates_mm: Vec<f64>,
    pub print_end: Option<PrintEnd>,
    pub print_message: Option<String>,
    pub end_guessed: bool,
    /// The last reported state was printing / paused.
    pub running: bool,
    /// When the print went idle without an end event.
    pub idle_since: Option<Instant>,
    /// Never had a `current` message (socket not synced yet).
    pub synced: bool,
    /// A new print began and OctoPrint hasn't reported its own progress yet (its
    /// first messages can still carry the last print's 100 %).
    pub progress_stale: bool,
}

fn temp_of(v: &Value) -> Option<TempReading> {
    Some(TempReading {
        actual: v.get("actual").and_then(Value::as_f64)?,
        target: v.get("target").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

/// `job.filament` → per-tool mm, by tool index (`tool0`, `tool1`, …).
pub fn tool_estimates(filament: &Value) -> Vec<f64> {
    let Some(map) = filament.as_object() else {
        return Vec::new();
    };
    let mut by_tool: Vec<(usize, f64)> = map
        .iter()
        .filter_map(|(k, v)| {
            let i = k.strip_prefix("tool")?.parse::<usize>().ok()?;
            Some((i, v.get("length").and_then(Value::as_f64)?))
        })
        .collect();
    by_tool.sort_by_key(|(i, _)| *i);
    let n = by_tool.last().map(|(i, _)| i + 1).unwrap_or(0);
    let mut out = vec![0.0; n];
    for (i, mm) in by_tool {
        out[i] = mm;
    }
    out
}

impl OctoState {
    /// Merge a push `current` / `history` payload (also the shape of `/api/job` +
    /// `/api/printer` combined).
    pub fn apply_current(&mut self, v: &Value, now: Instant) {
        self.synced = true;
        if let Some(st) = v.get("state") {
            if let Some(f) = st.get("flags") {
                self.flags = Flags::parse(f);
            }
            if let Some(t) = st.get("text").and_then(Value::as_str) {
                self.state_text = t.to_owned();
            }
        }
        // `temps` is a short history; the newest entry is last.
        if let Some(last) = v
            .get("temps")
            .and_then(Value::as_array)
            .and_then(|a| a.last())
        {
            if let Some(t) = last.get("tool0").and_then(temp_of) {
                self.nozzle = Some(t);
            }
            if let Some(t) = last.get("bed").and_then(temp_of) {
                self.bed = Some(t);
            }
        }
        if let Some(job) = v.get("job") {
            self.filename = job
                .pointer("/file/path")
                .or_else(|| job.pointer("/file/name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let Some(f) = job.get("filament") {
                let est = tool_estimates(f);
                if !est.is_empty() || self.filename.is_none() {
                    self.tool_estimates_mm = est;
                }
            }
        }
        // A print starting with this message: its first progress may be stale.
        if !self.running
            && matches!(
                map_state(self.flags),
                PrinterState::Printing | PrinterState::Paused
            )
        {
            self.progress_stale = true;
        }
        if let Some(p) = v.get("progress") {
            let completion = p
                .get("completion")
                .and_then(Value::as_f64)
                .map(|c| (c / 100.0).clamp(0.0, 1.0));
            self.progress = match completion {
                Some(c) if self.progress_stale && c >= 0.999 => None,
                Some(c) => {
                    self.progress_stale = false;
                    Some(c)
                }
                None => None,
            };
            self.print_time = p.get("printTime").and_then(Value::as_f64);
            self.time_left = p.get("printTimeLeft").and_then(Value::as_f64);
        }
        self.settle(now);
    }

    /// An OctoPrint event.
    pub fn apply_event(&mut self, kind: &str, payload: &Value, now: Instant) {
        match kind {
            "PrintStarted" => {
                self.print_end = None;
                self.print_message = None;
                self.end_guessed = false;
                self.idle_since = None;
                self.running = true;
                self.progress = None;
                self.progress_stale = true;
                self.tool_estimates_mm.clear();
            }
            "PrintDone" => self.ended(PrintEnd::Complete, None),
            "PrintCancelled" => self.ended(PrintEnd::Cancelled, None),
            "PrintFailed" => {
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("");
                if reason == "cancelled" {
                    self.ended(PrintEnd::Cancelled, None);
                } else {
                    let msg = payload
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("OctoPrint: print failed ({reason})"));
                    self.ended(PrintEnd::Error, Some(msg));
                }
            }
            "Error" => {
                if let Some(e) = payload.get("error").and_then(Value::as_str) {
                    self.print_message = Some(e.to_owned());
                }
            }
            // A fresh upload is analysed after it was selected: its estimate
            // arrives here, not in the job message.
            "MetadataAnalysisFinished" => {
                let path = payload.get("path").and_then(Value::as_str);
                let est = payload
                    .pointer("/result/filament")
                    .map(tool_estimates)
                    .unwrap_or_default();
                if path.is_some() && path == self.filename.as_deref() && !est.is_empty() {
                    self.tool_estimates_mm = est;
                }
            }
            _ => {}
        }
        self.settle(now);
    }

    fn ended(&mut self, end: PrintEnd, msg: Option<String>) {
        // A cancel also fires PrintFailed{reason: cancelled}; the first report wins.
        if self.print_end.is_some() && !self.end_guessed {
            return;
        }
        self.print_end = Some(end);
        self.end_guessed = false;
        if msg.is_some() {
            self.print_message = msg;
        }
    }

    /// Track running → idle transitions (the end-event grace).
    pub fn settle(&mut self, now: Instant) {
        match map_state(self.flags) {
            PrinterState::Printing | PrinterState::Paused => {
                if !self.running {
                    // Started without (or before) a PrintStarted event.
                    self.print_end = None;
                    self.end_guessed = false;
                    self.print_message = None;
                }
                self.running = true;
                self.idle_since = None;
            }
            _ if self.running => {
                if self.print_end.is_some() {
                    self.running = false;
                    self.idle_since = None;
                } else {
                    let since = *self.idle_since.get_or_insert(now);
                    if now.duration_since(since) >= END_GRACE {
                        let done = self.progress.is_some_and(|p| p >= 0.999);
                        self.print_end = Some(if done {
                            PrintEnd::Complete
                        } else {
                            PrintEnd::Cancelled
                        });
                        self.end_guessed = true;
                        self.running = false;
                        self.idle_since = None;
                    }
                }
            }
            _ => {}
        }
    }

    pub fn to_status(&self) -> PrinterStatus {
        let raw = if self.synced {
            map_state(self.flags)
        } else {
            PrinterState::Offline
        };
        // Still waiting for the end event: keep showing the print.
        let state = if self.running && !matches!(raw, PrinterState::Printing | PrinterState::Paused)
        {
            if raw == PrinterState::Offline {
                PrinterState::Offline
            } else {
                PrinterState::Printing
            }
        } else {
            raw
        };
        let message = (!self.state_text.is_empty()
            && !matches!(state, PrinterState::Idle | PrinterState::Printing))
        .then(|| self.state_text.clone());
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
            waiting_at_printer: false,
            filament_runout: None,
            tool_used_mm: Vec::new(),
            tool_progress: Vec::new(),
            streamed_by_foreman: false,
            dialog: None,
            printer_material: None,
            gcode: None,
            machine: None,
            motion: None,
        }
    }

    /// Connection lost: offline, but remember a running print (it ends unconfirmed
    /// if it is gone when we're back).
    pub fn lost(&mut self) {
        self.synced = false;
        self.idle_since = None;
    }
}

// ---------------------------------------------------------------------------
// Capabilities (pure parsing)
// ---------------------------------------------------------------------------

/// Profile facts: `(bed (x, y), extruders, nozzle, heated bed, model)`.
pub fn apply_profile(caps: &mut PrinterCapabilities, profile: &Value) {
    let vol = profile.get("volume");
    let w = vol.and_then(|v| v.get("width")).and_then(Value::as_f64);
    let d = vol.and_then(|v| v.get("depth")).and_then(Value::as_f64);
    caps.bed_size = w.zip(d).filter(|(w, d)| *w > 0.0 && *d > 0.0);
    caps.extruder_count = profile
        .pointer("/extruder/count")
        .and_then(Value::as_u64)
        .map(|n| n.max(1) as u32)
        .unwrap_or(1);
    caps.nozzle_diameter = profile
        .pointer("/extruder/nozzleDiameter")
        .and_then(Value::as_f64);
    caps.printer_model = profile
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| profile.get("name").and_then(Value::as_str))
        .map(str::to_owned);
}

/// The active profile from `/api/printerprofiles` and `/api/connection`'s
/// `current.printerProfile` (else the default one).
pub fn active_profile<'a>(profiles: &'a Value, current: Option<&str>) -> Option<&'a Value> {
    let map = profiles.get("profiles")?.as_object()?;
    current
        .and_then(|id| map.get(id))
        .or_else(|| {
            map.values()
                .find(|p| p.get("default").and_then(Value::as_bool) == Some(true))
        })
        .or_else(|| map.values().next())
}

/// Spool plugins from the plugin manager list (`plugins[].{key, enabled}`, None
/// when it couldn't be read) and `/api/settings` `plugins`.
pub fn spool_plugins(installed: Option<&Value>, settings_plugins: &Value) -> Vec<HostSpoolPlugin> {
    let enabled = |kind: HostSpoolPluginKind| -> bool {
        match installed
            .and_then(|v| v.get("plugins"))
            .and_then(Value::as_array)
        {
            Some(list) => list.iter().any(|p| {
                p.get("key")
                    .and_then(Value::as_str)
                    .is_some_and(|k| k.eq_ignore_ascii_case(kind.octoprint_key()))
                    && p.get("enabled").and_then(Value::as_bool).unwrap_or(true)
            }),
            // No plugin manager access: a plugin's settings are only served while it
            // is loaded.
            None => settings_plugins.get(kind.octoprint_key()).is_some(),
        }
    };
    let mut out = Vec::new();
    for kind in [
        HostSpoolPluginKind::Spoolman,
        HostSpoolPluginKind::SpoolManager,
        HostSpoolPluginKind::FilamentManager,
    ] {
        if !enabled(kind) {
            continue;
        }
        let s = settings_plugins.get(kind.octoprint_key());
        let (url, selected) = if kind == HostSpoolPluginKind::Spoolman {
            let url = s
                .and_then(|s| s.get("spoolmanUrl"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let mut selected: Vec<ToolSpool> = s
                .and_then(|s| s.get("selectedSpoolIds"))
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(tool, v)| {
                            let tool = tool.parse::<u32>().ok()?;
                            let id = v.get("spoolId")?;
                            let spool_id = id
                                .as_i64()
                                .or_else(|| id.as_str().and_then(|s| s.trim().parse().ok()))?;
                            Some(ToolSpool { tool, spool_id })
                        })
                        .collect()
                })
                .unwrap_or_default();
            selected.sort_by_key(|t| t.tool);
            (url, selected)
        } else {
            (None, Vec::new())
        };
        out.push(HostSpoolPlugin {
            kind,
            url,
            selected,
        });
    }
    out
}

/// Webcams configured in `/api/settings` `webcam` (enabled, with a snapshot or a
/// stream). Relative and `localhost` addresses are resolved against `base`
/// (`localhost` on the OctoPrint host means the OctoPrint host).
pub fn configured_webcams(webcam: &Value, base: &str) -> Vec<WebcamInfo> {
    if webcam.get("webcamEnabled").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let list: Vec<Value> = match webcam.get("webcams").and_then(Value::as_array) {
        Some(l) => l.clone(),
        None => vec![json!({
            "name": "webcam",
            "compat": {"snapshot": webcam.get("snapshotUrl"), "stream": webcam.get("streamUrl")}
        })],
    };
    list.iter()
        .filter_map(|w| {
            let c = w.get("compat").unwrap_or(w);
            let snap = c
                .get("snapshot")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .filter(|_| {
                    w.get("canSnapshot")
                        .and_then(Value::as_bool)
                        .unwrap_or(true)
                });
            let stream = c
                .get("stream")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            if snap.is_none() && stream.is_none() {
                return None;
            }
            Some(WebcamInfo {
                name: w
                    .get("displayName")
                    .or_else(|| w.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("webcam")
                    .to_owned(),
                snapshot_url: snap.and_then(|s| resolve_url(base, s)),
                stream_url: stream.and_then(|s| resolve_url(base, s)),
            })
        })
        .collect()
}

fn resolve_url(base: &str, s: &str) -> Option<String> {
    let base_url = url::Url::parse(base).ok()?;
    let mut u = base_url.join(s.trim()).ok()?;
    if matches!(
        u.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    ) {
        u.set_host(base_url.host_str()).ok()?;
    }
    Some(u.to_string())
}

/// A snapshot URL that answers with an image.
async fn snapshot_works(http: &reqwest::Client, url: &str) -> bool {
    let Ok(resp) = http.get(url).timeout(Duration::from_secs(4)).send().await else {
        return false;
    };
    resp.status().is_success()
        && resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("image/"))
}

// ---------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------

struct Shared {
    config: OctoPrintConfig,
    http: reqwest::Client,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    state: RwLock<OctoState>,
    caps: RwLock<Option<PrinterCapabilities>>,
    last_published: Mutex<Option<String>>,
}

pub struct OctoPrintDriver {
    shared: Arc<Shared>,
    shutdown_tx: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    files: Arc<OctoPrintFiles>,
}

impl Shared {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.config.url.trim_end_matches('/'))
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let r = self.http.request(method, self.url(path));
        match self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
            Some(k) => r.header("X-Api-Key", k),
            None => r,
        }
    }

    async fn get_json(&self, path: &str) -> Result<Value, AppError> {
        let resp = self
            .req(reqwest::Method::GET, path)
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?.json().await.map_err(http_err)
    }

    async fn post(&self, path: &str, body: Value) -> Result<(), AppError> {
        let resp = self
            .req(reqwest::Method::POST, path)
            .json(&body)
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?;
        Ok(())
    }

    fn ws_url(&self) -> Result<String, AppError> {
        let mut u = url::Url::parse(&self.config.url)
            .map_err(|e| AppError::Driver(format!("invalid URL: {e}")))?;
        let scheme = match u.scheme() {
            "http" | "ws" => "ws",
            "https" | "wss" => "wss",
            s => return Err(AppError::Driver(format!("unsupported scheme: {s}"))),
        };
        u.set_scheme(scheme)
            .map_err(|_| AppError::Driver("bad URL scheme".into()))?;
        let path = format!("{}/sockjs/websocket", u.path().trim_end_matches('/'));
        u.set_path(&path);
        Ok(u.to_string())
    }

    /// Read profile, version, plugins and webcams.
    async fn read_caps(&self) -> Result<PrinterCapabilities, AppError> {
        let mut caps = PrinterCapabilities {
            extruder_count: 1,
            ..Default::default()
        };
        let version = self.get_json("/api/version").await?;
        caps.firmware_version = version
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let connection = self.get_json("/api/connection").await.ok();
        let current = connection
            .as_ref()
            .and_then(|c| c.pointer("/current/printerProfile"))
            .and_then(Value::as_str);
        if let Ok(profiles) = self.get_json("/api/printerprofiles").await {
            if let Some(p) = active_profile(&profiles, current) {
                apply_profile(&mut caps, p);
            }
        }
        let settings = self.get_json("/api/settings").await.unwrap_or(Value::Null);
        let installed = self.get_json("/plugin/pluginmanager/plugins").await.ok();
        caps.host_spool_plugins = spool_plugins(
            installed.as_ref(),
            settings.get("plugins").unwrap_or(&Value::Null),
        );
        for cam in configured_webcams(
            settings.get("webcam").unwrap_or(&Value::Null),
            &self.config.url,
        ) {
            // Only a camera that answers: a default config without a camera
            // must read "No camera", not a broken picture.
            if let Some(s) = cam.snapshot_url.as_deref() {
                if snapshot_works(&self.http, s).await {
                    caps.webcams.push(cam);
                }
            }
        }
        Ok(caps)
    }

    async fn refresh_caps(&self) {
        match self.read_caps().await {
            Ok(c) => *self.caps.write().await = Some(c),
            Err(e) => warn!(printer_id = self.config.printer_id, "octoprint caps: {e}"),
        }
    }

    async fn publish(&self) {
        let status = self.state.read().await.to_status();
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

    async fn passive_login(&self) -> Result<String, AppError> {
        let resp = self
            .req(reqwest::Method::POST, "/api/login")
            .json(&json!({ "passive": true }))
            .send()
            .await
            .map_err(http_err)?;
        let v: Value = check(resp).await?.json().await.map_err(http_err)?;
        let name = v.get("name").and_then(Value::as_str).unwrap_or("");
        let session = v.get("session").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() || session.is_empty() {
            return Err(AppError::Driver(
                "OctoPrint login gave no session: check the API key".into(),
            ));
        }
        Ok(format!("{name}:{session}"))
    }

    /// One socket session; Ok on shutdown, Err when the connection is lost.
    async fn run_once(
        &self,
        shutdown: &mut watch::Receiver<bool>,
        last_connect: &mut Option<Instant>,
    ) -> Result<(), AppError> {
        let auth = self.passive_login().await?;
        let ws_url = self.ws_url()?;
        let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url)
            .await
            .map_err(|e| AppError::Driver(format!("octoprint websocket: {e}")))?;
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            json!({ "auth": auth }).to_string().into(),
        ))
        .await
        .map_err(|e| AppError::Driver(format!("octoprint websocket auth: {e}")))?;
        info!(printer_id = self.config.printer_id, "octoprint: connected");
        let _ = self.bus_tx.send(ServerEvent::PrinterConnection {
            printer_id: self.config.printer_id,
            event: ConnectionEvent {
                kind: ConnectionEventKind::Online,
                active_path: None,
            },
        });
        self.refresh_caps().await;
        let mut caps_tick = tokio::time::interval(CAPS_REFRESH);
        caps_tick.tick().await;
        let mut grace_tick = tokio::time::interval(Duration::from_secs(1));
        let mut estimate_tried: Option<(String, Instant)> = None;
        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                _ = caps_tick.tick() => self.refresh_caps().await,
                _ = grace_tick.tick() => {
                    self.state.write().await.settle(Instant::now());
                    self.fill_estimate(&mut estimate_tried).await;
                    self.publish().await;
                    self.reconnect_serial(last_connect).await;
                }
                msg = ws.next() => {
                    let msg = match msg {
                        Some(Ok(m)) => m,
                        Some(Err(e)) => return Err(AppError::Driver(format!("octoprint websocket: {e}"))),
                        None => return Err(AppError::Driver("octoprint websocket closed".into())),
                    };
                    let text = match msg {
                        tokio_tungstenite::tungstenite::Message::Text(t) => t.to_string(),
                        tokio_tungstenite::tungstenite::Message::Close(_) => {
                            return Err(AppError::Driver("octoprint closed the websocket".into()))
                        }
                        _ => continue,
                    };
                    let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                    if self.handle(&v).await {
                        self.refresh_caps().await;
                    }
                    self.publish().await;
                }
            }
        }
    }

    /// Apply one push message; true when capabilities should be re-read.
    async fn handle(&self, v: &Value) -> bool {
        let now = Instant::now();
        if let Some(c) = v.get("current").or_else(|| v.get("history")) {
            self.state.write().await.apply_current(c, now);
            return false;
        }
        if let Some(e) = v.get("event") {
            let kind = e.get("type").and_then(Value::as_str).unwrap_or("");
            let payload = e.get("payload").cloned().unwrap_or(Value::Null);
            debug!(printer_id = self.config.printer_id, kind, "octoprint event");
            self.state.write().await.apply_event(kind, &payload, now);
            return matches!(
                kind,
                "Connected" | "SettingsUpdated" | "PrinterProfileModified" | "PluginsEnabled"
            );
        }
        false
    }

    /// The job message carries no filament estimate when OctoPrint's analysis
    /// hadn't finished as the file was selected (a fresh upload): read it from the
    /// file's analysis instead, every 10 s until there is one.
    async fn fill_estimate(&self, tried: &mut Option<(String, Instant)>) {
        let file = {
            let s = self.state.read().await;
            if !s.running || !s.tool_estimates_mm.is_empty() {
                return;
            }
            match &s.filename {
                Some(f) => f.clone(),
                None => return,
            }
        };
        if tried
            .as_ref()
            .is_some_and(|(f, t)| *f == file && t.elapsed() < Duration::from_secs(10))
        {
            return;
        }
        *tried = Some((file.clone(), Instant::now()));
        debug!(
            printer_id = self.config.printer_id,
            file, "octoprint: reading file analysis"
        );
        let Ok(mut url) = url::Url::parse(&self.url("/api/files/local")) else {
            return;
        };
        if let Ok(mut seg) = url.path_segments_mut() {
            seg.extend(file.split('/'));
        }
        let req = self.http.get(url);
        let req = match self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
            Some(k) => req.header("X-Api-Key", k),
            None => req,
        };
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                debug!(
                    printer_id = self.config.printer_id,
                    file, "octoprint: file analysis: {e}"
                );
                return;
            }
        };
        let v = match resp.json::<Value>().await {
            Ok(v) => v,
            Err(e) => {
                debug!(
                    printer_id = self.config.printer_id,
                    file, "octoprint: file analysis: {e}"
                );
                return;
            }
        };
        let est = v
            .pointer("/gcodeAnalysis/filament")
            .map(tool_estimates)
            .unwrap_or_default();
        debug!(
            printer_id = self.config.printer_id,
            file,
            ?est,
            "octoprint: file analysis estimate"
        );
        if !est.is_empty() {
            let mut s = self.state.write().await;
            if s.filename.as_deref() == Some(file.as_str()) {
                s.tool_estimates_mm = est;
            }
        }
    }

    /// Serial link closed (printer restarted or unplugged): ask OctoPrint to
    /// connect again, at most every [`SERIAL_RETRY`].
    async fn reconnect_serial(&self, last: &mut Option<Instant>) {
        let s = self.state.read().await;
        let closed = s.synced && !s.flags.operational && !s.flags.error && s.flags.closed_or_error;
        drop(s);
        if !closed || last.is_some_and(|t| t.elapsed() < SERIAL_RETRY) {
            return;
        }
        *last = Some(Instant::now());
        match self
            .post("/api/connection", json!({ "command": "connect" }))
            .await
        {
            Ok(()) => info!(
                printer_id = self.config.printer_id,
                "octoprint: printer link closed, asked OctoPrint to connect"
            ),
            Err(e) => debug!(
                printer_id = self.config.printer_id,
                "octoprint connect: {e}"
            ),
        }
    }
}

impl OctoPrintDriver {
    pub fn new(config: OctoPrintConfig, bus_tx: Arc<broadcast::Sender<ServerEvent>>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let files = Arc::new(OctoPrintFiles::new(&config.url, config.api_key.clone()));
        Self {
            shared: Arc::new(Shared {
                config,
                http,
                bus_tx,
                state: RwLock::new(OctoState::default()),
                caps: RwLock::new(None),
                last_published: Mutex::new(None),
            }),
            shutdown_tx,
            task: Mutex::new(None),
            files,
        }
    }

    fn spawn_loop(&self) -> tokio::task::JoinHandle<()> {
        let shared = Arc::clone(&self.shared);
        let mut shutdown = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            let printer_id = shared.config.printer_id;
            let mut backoff = Duration::from_secs(1);
            let mut last_connect = None;
            loop {
                if *shutdown.borrow() {
                    break;
                }
                let started = Instant::now();
                match shared.run_once(&mut shutdown, &mut last_connect).await {
                    Ok(()) => break,
                    Err(e) => {
                        warn!(printer_id, "octoprint: connection lost: {e}");
                        shared.state.write().await.lost();
                        let _ = shared.bus_tx.send(ServerEvent::PrinterConnection {
                            printer_id,
                            event: ConnectionEvent {
                                kind: ConnectionEventKind::Offline,
                                active_path: None,
                            },
                        });
                        shared.publish().await;
                    }
                }
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_secs(1);
                }
                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {}
                    _ = shutdown.changed() => break,
                }
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        })
    }
}

/// The REST call for a command: `(path, body)`, or None when OctoPrint's API
/// has no way to do it.
pub fn command_request(cmd: &PrinterCommand) -> Option<(&'static str, Value)> {
    Some(match cmd {
        PrinterCommand::Pause => ("/api/job", json!({"command": "pause", "action": "pause"})),
        PrinterCommand::Resume => ("/api/job", json!({"command": "pause", "action": "resume"})),
        PrinterCommand::Cancel => ("/api/job", json!({"command": "cancel"})),
        PrinterCommand::SetNozzleTemp { target } => (
            "/api/printer/tool",
            json!({"command": "target", "targets": {"tool0": target}}),
        ),
        PrinterCommand::SetBedTemp { target } => (
            "/api/printer/bed",
            json!({"command": "target", "target": target}),
        ),
        PrinterCommand::Home { axes } => {
            let axes: Vec<String> = if axes.is_empty() {
                vec!["x".into(), "y".into(), "z".into()]
            } else {
                axes.iter().map(|a| a.to_lowercase()).collect()
            };
            (
                "/api/printer/printhead",
                json!({"command": "home", "axes": axes}),
            )
        }
        PrinterCommand::Jog { x, y, z, speed } => {
            let mut b = json!({"command": "jog", "absolute": false});
            for (k, v) in [("x", x), ("y", y), ("z", z)] {
                if let Some(v) = v {
                    b[k] = json!(v);
                }
            }
            if let Some(s) = speed {
                b["speed"] = json!(s);
            }
            ("/api/printer/printhead", b)
        }
        PrinterCommand::Extrude { length, speed } => {
            let mut b = json!({"command": "extrude", "amount": length});
            if *speed > 0.0 {
                b["speed"] = json!(speed);
            }
            ("/api/printer/tool", b)
        }
        PrinterCommand::MotorsOff => ("/api/printer/command", json!({"commands": ["M18"]})),
        PrinterCommand::EmergencyStop => ("/api/printer/command", json!({"commands": ["M112"]})),
        PrinterCommand::Gcode { command } => {
            let lines: Vec<&str> = command
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            ("/api/printer/command", json!({"commands": lines}))
        }
        PrinterCommand::BabyStep { .. }
        | PrinterCommand::SetLight { .. }
        | PrinterCommand::SetSpeedLevel { .. }
        | PrinterCommand::SetFan { .. }
        | PrinterCommand::SetToolTemp { .. }
        | PrinterCommand::SetChamberTemp { .. }
        | PrinterCommand::Macro { .. }
        | PrinterCommand::DialogAction { .. } => return None,
    })
}

#[async_trait]
impl PrinterDriver for OctoPrintDriver {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        let handle = self.spawn_loop();
        *self.task.lock().await = Some(handle);
        tokio::time::sleep(Duration::from_secs(2)).await;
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
        let Some((path, body)) = command_request(&cmd) else {
            return Err(AppError::NotImplemented(
                "OctoPrint's API has no babystep, macro or light control".into(),
            ));
        };
        self.shared.post(path, body).await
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
        self.files.select_and_print(path).await
    }

    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(self.shared.state.read().await.to_status())
    }

    /// OctoPrint-Spoolman's selection (`POST /plugin/Spoolman/self/spool`).
    async fn set_active_spool(&self, tool: u32, spool_id: Option<i64>) -> Result<(), AppError> {
        let has_plugin = self.shared.caps.read().await.as_ref().is_some_and(|c| {
            c.host_spool_plugins
                .iter()
                .any(|p| p.kind == HostSpoolPluginKind::Spoolman)
        });
        if !has_plugin {
            return Err(AppError::NotImplemented(
                "OctoPrint has no Spoolman plugin; the spool is assigned in Foreman".into(),
            ));
        }
        let id = spool_id.map(|i| i.to_string());
        self.shared
            .post(
                "/plugin/Spoolman/self/spool",
                json!({ "toolIdx": tool, "spoolId": id }),
            )
            .await?;
        self.shared.refresh_caps().await;
        let _ = self.shared.bus_tx.send(ServerEvent::SpoolLoaded {
            printer_id: self.shared.config.printer_id,
            tool,
            spool_id,
        });
        Ok(())
    }

    fn storage(&self) -> Option<Arc<dyn PrinterStorage>> {
        Some(self.files.clone())
    }
}

#[cfg(test)]
#[path = "octoprint_tests.rs"]
mod tests;
