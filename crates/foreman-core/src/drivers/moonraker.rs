//! Moonraker WebSocket JSON-RPC driver.
//!
//! Connects via WebSocket, subscribes to Klipper object updates, merges
//! partial status updates into a full `PrinterStatus`, and publishes events
//! on the Foreman event bus.
//!
//! Key Moonraker JSON-RPC methods used:
//! - `server.info` — server state, klipper version
//! - `printer.objects.list` — available Klipper objects
//! - `printer.objects.subscribe` — subscribe to object changes
//! - `printer.objects.query` — one-shot query for config data
//! - `server.webcams.list` — webcam list
//!
//! Subscribed objects: print_stats, extruder, heater_bed, virtual_sdcard,
//! display_status, toolhead, webhooks.
//!
//! Partial updates arrive as `notify_status_update` notifications and are
//! merged into the cached status. Events are throttled to max 2/s per printer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use tracing::{debug, error, info, warn};

use crate::driver::{
    PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile, ShakeTuneCaps, WebcamInfo,
};
use crate::drivers::klipper_lights::{self, KlipperLight};
use crate::drivers::moonraker_files::MoonrakerFiles;
use crate::drivers::print_plan::{self, PlanStatus, PrintPlan};
use crate::error::AppError;
use crate::events::{
    ConnectionEvent, ConnectionEventKind, GcodeProgress, MachineReadings, Motion, PrintEnd,
    PrinterState, PrinterStatus, ServerEvent, TempReading,
};
use crate::storage::PrinterStorage;

// ---------------------------------------------------------------------------
// JSON-RPC types
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct JsonRpcRequest {
    jsonrpc: &'static str,
    method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
    id: u64,
}

#[derive(Debug, Deserialize)]
struct JsonRpcResponse {
    id: Option<u64>,
    result: Option<Value>,
    error: Option<JsonRpcError>,
    method: Option<String>,
    params: Option<Vec<Value>>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

// ---------------------------------------------------------------------------
// Subscribed objects
// ---------------------------------------------------------------------------

/// The Klipper objects we subscribe to.
const SUBSCRIBED_OBJECTS: &[(&str, Option<&[&str]>)] = &[
    ("print_stats", None),
    ("extruder", Some(&["temperature", "target"])),
    ("heater_bed", Some(&["temperature", "target"])),
    (
        "virtual_sdcard",
        Some(&["progress", "file_path", "file_position"]),
    ),
    ("motion_report", Some(&["live_position"])),
    (
        "gcode_move",
        Some(&["homing_origin", "gcode_position", "absolute_coordinates"]),
    ),
    ("display_status", Some(&["message", "progress"])),
    ("toolhead", Some(&["position", "homed_axes"])),
    ("webhooks", Some(&["state", "state_message"])),
];

/// How long a `/printer/gcode/script` call may run before Foreman gives up on it.
const GCODE_SCRIPT_TIMEOUT: Duration = Duration::from_secs(600);

/// Relative move script. Each command needs its own line: Klipper reads the first
/// word of a line as the command and the rest as its parameters, so `G91 G1 X10`
/// would run only G91 and never move.
fn jog_gcode(x: Option<f64>, y: Option<f64>, z: Option<f64>, speed: Option<f64>) -> String {
    let mut mv = "G1".to_owned();
    for (axis, v) in [("X", x), ("Y", y), ("Z", z)] {
        if let Some(v) = v {
            mv.push_str(&format!(" {axis}{v:.3}"));
        }
    }
    if let Some(s) = speed {
        mv.push_str(&format!(" F{s:.0}"));
    }
    format!("G91\n{mv}\nG90")
}

/// Whether a `notify_filelist_changed` payload is a graph appearing in Shake&Tune's
/// result folder (`folder` is the configured path; Moonraker's is root-relative).
fn is_new_result(change: &Value, folder: &str) -> bool {
    let item = change.get("item");
    let field = |key: &str| item.and_then(|i| i.get(key)).and_then(Value::as_str);
    let dir = folder
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(folder);
    field("root") == Some("config")
        && field("path")
            .is_some_and(|p| p.ends_with(".png") && p.split('/').any(|segment| segment == dir))
}

/// `[spoolman] server:` from a `server.config` result (`{"config": {"spoolman": {...}}}`;
/// older Moonraker nests it under `"config"` once more).
pub(crate) fn spoolman_server_of(result: &Value) -> Option<String> {
    let cfg = result.get("config").unwrap_or(result);
    cfg.get("spoolman")
        .and_then(|s| s.get("server"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Config objects read at connect (and after Klippy restarts) for capabilities.
fn config_query_params() -> Value {
    json!({
        "objects": {
            "configfile": ["settings"],
            "toolhead": ["axis_maximum", "axis_minimum"]
        }
    })
}

/// Klipper's two kinds of filament sensor. Their object names are per printer, so
/// they are subscribed once `printer.objects.list` has named them.
const FILAMENT_SENSOR_PREFIXES: [&str; 2] = ["filament_switch_sensor ", "filament_motion_sensor "];

fn filament_sensors(objects_list: &Value) -> Vec<String> {
    objects_list
        .get("objects")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|n| FILAMENT_SENSOR_PREFIXES.iter().any(|p| n.starts_with(p)))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A subscribe replaces the connection's earlier one, so this repeats the fixed
/// objects along with the sensors and lights.
fn subscription_objects_with(sensors: &[String], lights: &[String]) -> Value {
    let mut objects = subscription_objects();
    if let Some(map) = objects.as_object_mut() {
        for name in sensors {
            map.insert(name.clone(), json!(["filament_detected", "enabled"]));
        }
        for name in lights {
            map.insert(name.clone(), json!(klipper_lights::fields(name)));
        }
    }
    objects
}

fn subscription_objects() -> Value {
    let mut map = serde_json::Map::new();
    for (name, fields) in SUBSCRIBED_OBJECTS {
        let val = match fields {
            Some(fs) => Value::Array(fs.iter().map(|f| Value::String(f.to_string())).collect()),
            None => Value::Null,
        };
        map.insert(name.to_string(), val);
    }
    Value::Object(map)
}

// ---------------------------------------------------------------------------
// Internal cached state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct CachedStatus {
    state: PrinterState,
    nozzle_actual: f64,
    nozzle_target: f64,
    bed_actual: f64,
    bed_target: f64,
    progress: f64,
    filename: Option<String>,
    print_duration: f64,
    display_message: Option<String>,
    print_end: Option<PrintEnd>,
    print_message: Option<String>,
    filament_used_mm: Option<f64>,
    /// The running print's G-code, read.
    plan: PrintPlan,
    /// Counts the files asked for, so a late answer for an earlier print is dropped.
    plan_no: u64,
    /// The last file read, for when it can't be read again after a reconnect: falling
    /// back to bytes mid-print would look like another print.
    last_read: Option<(String, Arc<gcode_stats::Stats>)>,
    /// Share of its filament per tool; kept after the print for the closing deduction.
    tool_progress: Vec<f64>,
    /// Filament sensors by object name: (filament detected, enabled).
    sensors: std::collections::BTreeMap<String, (Option<bool>, Option<bool>)>,
    /// `print_stats.filename` only: `filename` may hold the absolute path.
    print_file: Option<String>,
    file_position: Option<u64>,
    live_position: Option<[f64; 3]>,
    gcode_offset: [f64; 3],
    gcode_position: Option<[f64; 3]>,
    absolute_coordinates: Option<bool>,
    /// `toolhead.homed_axes`, e.g. `"xy"`; `""` = none.
    homed_axes: Option<String>,
    /// Lights by Klipper object name (`neopixel caselight`, `output_pin light`).
    lights: std::collections::BTreeMap<String, KlipperLight>,
}

/// The first three numbers of a Klipper coordinate list.
fn xyz(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
    ])
}

impl CachedStatus {
    fn running(&self) -> bool {
        matches!(self.state, PrinterState::Printing | PrinterState::Paused)
    }

    /// The file to read for a print that just showed up, with the number to hand its
    /// plan back under. Asked once per print.
    fn wants_plan(&mut self) -> Option<(u64, String)> {
        if !self.running() || !matches!(self.plan, PrintPlan::None) {
            return None;
        }
        let file = self.print_file.clone()?;
        self.plan_no += 1;
        self.plan = PrintPlan::Loading(self.plan_no);
        Some((self.plan_no, file))
    }

    fn set_plan(&mut self, no: u64, stats: Option<Arc<gcode_stats::Stats>>) {
        if !matches!(self.plan, PrintPlan::Loading(n) if n == no) {
            return;
        }
        if let (Some(stats), Some(file)) = (&stats, &self.print_file) {
            self.last_read = Some((file.clone(), Arc::clone(stats)));
        }
        let known = || {
            let (file, stats) = self.last_read.as_ref()?;
            (Some(file) == self.print_file.as_ref()).then(|| Arc::clone(stats))
        };
        self.plan = stats
            .or_else(known)
            .map_or(PrintPlan::Failed, PrintPlan::Ready);
        self.note_tool_progress();
    }

    fn note_tool_progress(&mut self) {
        if let (true, PrintPlan::Ready(stats), Some(at)) =
            (self.running(), &self.plan, self.file_position)
        {
            self.tool_progress = print_plan::tool_progress(stats, at);
        }
    }

    /// What the plan says about the running print.
    fn planned(&self) -> Option<PlanStatus> {
        match (&self.plan, self.file_position) {
            (PrintPlan::Ready(stats), Some(at)) if self.running() => {
                Some(print_plan::status_at(stats, at))
            }
            _ => None,
        }
    }

    /// Where the running print is in its file.
    fn gcode_progress(&self, plan: Option<&PlanStatus>) -> Option<Box<GcodeProgress>> {
        if !self.running() {
            return None;
        }
        let o = self.gcode_offset;
        Some(Box::new(GcodeProgress {
            file: self.print_file.clone()?,
            position: self.file_position?,
            xyz: self
                .live_position
                .map(|p| (p[0] - o[0], p[1] - o[1], p[2] - o[2])),
            next_pause: plan.and_then(|p| p.next_pause.clone()),
            toolchanges: plan.and_then(|p| p.toolchanges),
        }))
    }

    fn motion(&self) -> Option<Box<Motion>> {
        if self.state == PrinterState::Offline
            || (self.gcode_position.is_none() && self.homed_axes.is_none())
        {
            return None;
        }
        Some(Box::new(Motion {
            position: match self.gcode_position {
                Some([x, y, z]) => [Some(x), Some(y), Some(z)],
                None => [None; 3],
            },
            absolute: self.absolute_coordinates,
            homed: self
                .homed_axes
                .as_ref()
                .map(|h| ['x', 'y', 'z'].map(|a| h.contains(a))),
        }))
    }

    /// Name of an enabled sensor that sees no filament, while the print is paused.
    fn filament_runout(&self) -> Option<String> {
        if self.state != PrinterState::Paused {
            return None;
        }
        self.sensors
            .iter()
            .find(|(_, (detected, enabled))| *detected == Some(false) && *enabled != Some(false))
            .map(|(name, _)| {
                name.split_once(' ')
                    .map_or_else(|| name.clone(), |(_, short)| short.to_owned())
            })
    }

    fn to_printer_status(&self) -> PrinterStatus {
        let plan = self.planned();
        PrinterStatus {
            state: self.state.clone(),
            nozzle: Some(TempReading {
                actual: self.nozzle_actual,
                target: self.nozzle_target,
            }),
            bed: Some(TempReading {
                actual: self.bed_actual,
                target: self.bed_target,
            }),
            // While the file is read the progress is unknown, not Klipper's byte share: the
            // two differ, and a jump back looks like another print to the job engine.
            progress: match (&plan, &self.plan) {
                (Some(p), _) => Some(p.progress),
                (None, PrintPlan::Loading(_)) if self.running() => None,
                _ => Some(self.progress),
            },
            filename: self.filename.clone(),
            print_duration: Some(self.print_duration),
            display_message: self.display_message.clone(),
            layer: plan.as_ref().and_then(|p| p.layer),
            total_layers: plan.as_ref().and_then(|p| p.total_layers),
            remaining_time: plan.as_ref().and_then(|p| p.remaining_time),
            fans: None,
            ams_trays: Vec::new(),
            tray_identity: Vec::new(),
            hms_codes: Vec::new(),
            print_end: self.print_end,
            print_message: self.print_message.clone(),
            filament_used_mm: self.filament_used_mm,
            tool_estimates_mm: Vec::new(),
            print_end_guessed: false,
            waiting_at_printer: false,
            filament_runout: self.filament_runout(),
            tool_used_mm: Vec::new(),
            tool_progress: self.tool_progress.clone(),
            streamed_by_foreman: false,
            dialog: None,
            printer_material: None,
            gcode: self.gcode_progress(plan.as_ref()),
            machine: (!self.lights.is_empty()).then(|| {
                Box::new(MachineReadings {
                    lights: self
                        .lights
                        .iter()
                        .map(|(name, l)| klipper_lights::reading(name, l))
                        .collect(),
                    ..Default::default()
                })
            }),
            motion: self.motion(),
        }
    }

    /// Merge a partial `notify_status_update` payload into this status.
    fn merge_update(&mut self, objects: &Value) {
        let was_running = self.running();
        let file = self.print_file.clone();
        self.merge_objects(objects);
        if self.running() && (!was_running || self.print_file != file) {
            // A new print, or back online: the file may be another, or changed.
            self.plan = PrintPlan::None;
            self.tool_progress.clear();
        }
        self.note_tool_progress();
    }

    fn merge_objects(&mut self, objects: &Value) {
        if let Some(obj) = objects.as_object() {
            for (key, val) in obj {
                match key.as_str() {
                    "extruder" => {
                        if let Some(t) = val.get("temperature").and_then(|v| v.as_f64()) {
                            self.nozzle_actual = t;
                        }
                        if let Some(t) = val.get("target").and_then(|v| v.as_f64()) {
                            self.nozzle_target = t;
                        }
                    }
                    "heater_bed" => {
                        if let Some(t) = val.get("temperature").and_then(|v| v.as_f64()) {
                            self.bed_actual = t;
                        }
                        if let Some(t) = val.get("target").and_then(|v| v.as_f64()) {
                            self.bed_target = t;
                        }
                    }
                    "virtual_sdcard" => {
                        if let Some(p) = val.get("progress").and_then(|v| v.as_f64()) {
                            self.progress = p;
                        }
                        if let Some(f) = val.get("file_path").and_then(|v| v.as_str()) {
                            self.filename = if f.is_empty() {
                                None
                            } else {
                                Some(f.to_owned())
                            };
                        }
                        if let Some(p) = val.get("file_position").and_then(Value::as_u64) {
                            self.file_position = Some(p);
                        }
                    }
                    "motion_report" => {
                        if let Some(p) = val.get("live_position").and_then(xyz) {
                            self.live_position = Some(p);
                        }
                    }
                    "gcode_move" => {
                        if let Some(o) = val.get("homing_origin").and_then(xyz) {
                            self.gcode_offset = o;
                        }
                        if let Some(p) = val.get("gcode_position").and_then(xyz) {
                            self.gcode_position = Some(p);
                        }
                        if let Some(a) = val.get("absolute_coordinates").and_then(Value::as_bool) {
                            self.absolute_coordinates = Some(a);
                        }
                    }
                    "toolhead" => {
                        if let Some(h) = val.get("homed_axes").and_then(Value::as_str) {
                            self.homed_axes = Some(h.to_owned());
                        }
                    }
                    "print_stats" => {
                        if let Some(s) = val.get("state").and_then(|v| v.as_str()) {
                            self.state = match s {
                                "printing" => PrinterState::Printing,
                                "paused" => PrinterState::Paused,
                                "error" => PrinterState::Error,
                                "complete" | "cancelled" | "standby" => PrinterState::Idle,
                                _ => PrinterState::Idle,
                            };
                            // Klipper keeps complete/cancelled/error until the next
                            // print or SDCARD_RESET_FILE (→ standby).
                            self.print_end = match s {
                                "complete" => Some(PrintEnd::Complete),
                                "cancelled" => Some(PrintEnd::Cancelled),
                                "error" => Some(PrintEnd::Error),
                                _ => None,
                            };
                        }
                        if let Some(m) = val.get("message").and_then(|v| v.as_str()) {
                            self.print_message = if m.is_empty() {
                                None
                            } else {
                                Some(m.to_owned())
                            };
                        }
                        if let Some(f) = val.get("filament_used").and_then(|v| v.as_f64()) {
                            self.filament_used_mm = Some(f);
                        }
                        if let Some(d) = val.get("print_duration").and_then(|v| v.as_f64()) {
                            self.print_duration = d;
                        }
                        if let Some(f) = val.get("filename").and_then(|v| v.as_str()) {
                            self.print_file = (!f.is_empty()).then(|| f.to_owned());
                            self.filename = if f.is_empty() {
                                None
                            } else {
                                Some(f.to_owned())
                            };
                        }
                    }
                    "display_status" => {
                        if let Some(m) = val.get("message").and_then(|v| v.as_str()) {
                            self.display_message = if m.is_empty() {
                                None
                            } else {
                                Some(m.to_owned())
                            };
                        }
                    }
                    "webhooks" => {
                        if let Some(s) = val.get("state").and_then(|v| v.as_str()) {
                            if s == "shutdown" || s == "error" {
                                self.state = PrinterState::Error;
                            }
                        }
                    }
                    name if FILAMENT_SENSOR_PREFIXES.iter().any(|p| name.starts_with(p)) => {
                        let sensor = self.sensors.entry(name.to_owned()).or_default();
                        if let Some(d) = val.get("filament_detected").and_then(Value::as_bool) {
                            sensor.0 = Some(d);
                        }
                        if let Some(e) = val.get("enabled").and_then(Value::as_bool) {
                            sensor.1 = Some(e);
                        }
                    }
                    name if self.lights.contains_key(name) => {
                        if let Some(l) = self.lights.get_mut(name) {
                            l.merge(val);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// WebSocket send helper
// ---------------------------------------------------------------------------

type WsSink = futures_util::stream::SplitSink<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Message,
>;

async fn ws_send_rpc(
    tx: &mut WsSink,
    id: u64,
    method: &str,
    params: Option<Value>,
) -> Result<(), AppError> {
    use tokio_tungstenite::tungstenite;
    let req = JsonRpcRequest {
        jsonrpc: "2.0",
        method: method.to_owned(),
        params,
        id,
    };
    let json = serde_json::to_string(&req).unwrap_or_else(|_| "{}".to_owned());
    tx.send(tungstenite::Message::Text(json.into()))
        .await
        .map_err(|e| AppError::Driver(format!("ws send: {e}")))
}

// ---------------------------------------------------------------------------
// MoonrakerDriver
// ---------------------------------------------------------------------------

/// Configuration for a Moonraker driver instance.
#[derive(Debug, Clone)]
pub struct MoonrakerConfig {
    /// Printer database ID.
    pub printer_id: i64,
    /// Full Moonraker URL, e.g. `http://10.0.0.177` (ws:// will be derived).
    pub url: String,
    /// Optional API key.
    pub api_key: Option<String>,
}

/// A Moonraker printer driver.
///
/// Internally spawns a background task that maintains the WebSocket connection,
/// subscribes to objects, and publishes events on the bus.
pub struct MoonrakerDriver {
    config: MoonrakerConfig,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    status: Arc<RwLock<CachedStatus>>,
    capabilities: Arc<RwLock<Option<PrinterCapabilities>>>,
    /// HTTP client for sending commands to Moonraker.
    http: reqwest::Client,
    /// Signals the background loop to stop.
    shutdown_tx: watch::Sender<bool>,
    /// Handle to the background task.
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// `/server/files/*` for the gcodes root.
    files: Arc<MoonrakerFiles>,
}

impl MoonrakerDriver {
    pub fn new(config: MoonrakerConfig, bus_tx: Arc<broadcast::Sender<ServerEvent>>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        let files = Arc::new(MoonrakerFiles::new(&config.url, config.api_key.clone()));
        Self {
            config,
            bus_tx,
            status: Arc::new(RwLock::new(CachedStatus::default())),
            capabilities: Arc::new(RwLock::new(None)),
            http,
            shutdown_tx,
            task: Mutex::new(None),
            files,
        }
    }

    /// `POST /printer/gcode/script`. Moonraker answers only when the script has
    /// finished: homing or a macro (heat soak, mesh) runs far past the client's
    /// 10 s default, so this request gets [`GCODE_SCRIPT_TIMEOUT`].
    fn gcode_script_request(&self, gcode: &str) -> reqwest::RequestBuilder {
        let url = format!("{}/printer/gcode/script", self.config.url);
        self.http
            .post(&url)
            .timeout(GCODE_SCRIPT_TIMEOUT)
            .query(&[("script", gcode)])
    }

    /// Derive the WebSocket URL from the configured HTTP URL.
    fn ws_url(&self) -> Result<String, AppError> {
        let parsed = url::Url::parse(&self.config.url)
            .map_err(|e| AppError::Driver(format!("invalid URL: {e}")))?;
        let scheme = match parsed.scheme() {
            "http" | "ws" => "ws",
            "https" | "wss" => "wss",
            s => return Err(AppError::Driver(format!("unsupported scheme: {s}"))),
        };
        let host = parsed
            .host_str()
            .ok_or_else(|| AppError::Driver("URL has no host".into()))?;
        let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        Ok(format!("{scheme}://{host}{port}/websocket"))
    }

    /// Spawn the background connection loop.
    fn spawn_loop(&self) -> tokio::task::JoinHandle<()> {
        let ws_url = match self.ws_url() {
            Ok(u) => u,
            Err(e) => {
                error!(printer_id = self.config.printer_id, "bad ws url: {e}");
                return tokio::spawn(async {});
            }
        };
        let printer_id = self.config.printer_id;
        let api_key = self.config.api_key.clone();
        let http_base = self.config.url.clone();
        let bus_tx = Arc::clone(&self.bus_tx);
        let status = Arc::clone(&self.status);
        let capabilities = Arc::clone(&self.capabilities);
        let files = Arc::clone(&self.files);
        let mut shutdown_rx = self.shutdown_tx.subscribe();

        tokio::spawn(async move {
            let mut backoff = Duration::from_secs(1);
            let max_backoff = Duration::from_secs(30);

            loop {
                // Check shutdown before attempting connect.
                if *shutdown_rx.borrow() {
                    break;
                }

                info!(printer_id, url = %ws_url, "moonraker: connecting");

                match Self::run_connection(
                    printer_id,
                    &ws_url,
                    &http_base,
                    api_key.as_deref(),
                    &bus_tx,
                    &status,
                    &capabilities,
                    &files,
                    &mut shutdown_rx,
                )
                .await
                {
                    Ok(()) => {
                        info!(printer_id, "moonraker: disconnected cleanly");
                        break;
                    }
                    Err(e) => {
                        warn!(printer_id, "moonraker: connection lost: {e}");
                        // Publish offline event.
                        let _ = bus_tx.send(ServerEvent::PrinterConnection {
                            printer_id,
                            event: ConnectionEvent {
                                kind: ConnectionEventKind::Offline,
                                active_path: None,
                            },
                        });
                        // Set status to offline.
                        {
                            let mut s = status.write().await;
                            s.state = PrinterState::Offline;
                        }
                        let _ = bus_tx.send(ServerEvent::PrinterStatus {
                            printer_id,
                            status: status.read().await.to_printer_status(),
                        });
                    }
                }

                // Check shutdown before sleeping.
                if *shutdown_rx.borrow() {
                    break;
                }

                info!(
                    printer_id,
                    backoff_secs = backoff.as_secs(),
                    "moonraker: reconnecting after backoff"
                );
                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {},
                    _ = shutdown_rx.changed() => { break; }
                }
                backoff = (backoff * 2).min(max_backoff);
            }
        })
    }

    /// Reads the print's file in the background; the next status carries what it says.
    fn load_plan(
        printer_id: i64,
        (no, path): (u64, String),
        files: &Arc<MoonrakerFiles>,
        status: &Arc<RwLock<CachedStatus>>,
    ) {
        let files = Arc::clone(files);
        let status = Arc::clone(status);
        tokio::spawn(async move {
            let stats = print_plan::load(files.as_ref(), printer_id, &path).await;
            status.write().await.set_plan(no, stats);
        });
    }

    /// Run a single WebSocket connection session. Returns Ok(()) on clean
    /// shutdown, Err on connection loss.
    #[allow(clippy::too_many_arguments)]
    async fn run_connection(
        printer_id: i64,
        ws_url: &str,
        http_base: &str,
        api_key: Option<&str>,
        bus_tx: &broadcast::Sender<ServerEvent>,
        status: &Arc<RwLock<CachedStatus>>,
        capabilities: &RwLock<Option<PrinterCapabilities>>,
        files: &Arc<MoonrakerFiles>,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Result<(), AppError> {
        use tokio_tungstenite::tungstenite;

        // Connect — API key, if present, is passed as a query parameter.
        // Moonraker accepts `?token=<key>` on the WebSocket URL.
        let connect_url = match api_key {
            Some(key) => format!("{ws_url}?token={key}"),
            None => ws_url.to_owned(),
        };

        // A dead address can hang the TCP connect for minutes; a path switch must not wait for it.
        let (ws, _) = tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async(&connect_url)) => r
                .map_err(|_| AppError::Driver("ws connect: timed out".into()))?
                .map_err(|e| AppError::Driver(format!("ws connect: {e}")))?,
            _ = shutdown_rx.changed() => return Ok(()),
        };

        let (mut ws_tx, mut ws_rx) = ws.split();
        let mut rpc_id: u64 = 1;

        // Publish online event.
        let _ = bus_tx.send(ServerEvent::PrinterConnection {
            printer_id,
            event: ConnectionEvent {
                kind: ConnectionEventKind::Online,
                active_path: None,
            },
        });

        // 1) server.info
        let server_info_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(&mut ws_tx, server_info_id, "server.info", None).await?;

        // 2) printer.objects.subscribe
        let subscribe_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(
            &mut ws_tx,
            subscribe_id,
            "printer.objects.subscribe",
            Some(json!({ "objects": subscription_objects() })),
        )
        .await?;

        // 3) Query config for capabilities.
        let config_query_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(
            &mut ws_tx,
            config_query_id,
            "printer.objects.query",
            Some(config_query_params()),
        )
        .await?;

        // 4) webcams
        let webcams_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(&mut ws_tx, webcams_id, "server.webcams.list", None).await?;

        // 5) macros
        let macros_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(&mut ws_tx, macros_id, "printer.objects.list", None).await?;

        // 6) [spoolman] link (errors "method not found" when not configured).
        let spoolman_id = rpc_id;
        rpc_id += 1;
        ws_send_rpc(&mut ws_tx, spoolman_id, "server.spoolman.status", None).await?;

        // 7) Moonraker's own config: which Spoolman its [spoolman] section points at
        // (the status call only says "connected"), so a link to another Spoolman than
        // this Foreman's can be told from one that reports here.
        let moonraker_config_id = rpc_id;
        ws_send_rpc(&mut ws_tx, moonraker_config_id, "server.config", None).await?;

        // Second subscribe, once the object list has named the filament sensors.
        let sensor_subscribe_id = moonraker_config_id + 1;

        // Throttle: max 2 status events per second.
        let min_interval = Duration::from_millis(500);
        let mut last_publish = Instant::now() - min_interval;

        // Message loop.
        loop {
            tokio::select! {
                msg = ws_rx.next() => {
                    let msg = match msg {
                        Some(Ok(m)) => m,
                        Some(Err(e)) => return Err(AppError::Driver(format!("ws read: {e}"))),
                        None => return Err(AppError::Driver("ws closed".into())),
                    };

                    let text = match msg {
                        tungstenite::Message::Text(t) => t,
                        tungstenite::Message::Ping(d) => {
                            let _ = ws_tx.send(tungstenite::Message::Pong(d)).await;
                            continue;
                        }
                        tungstenite::Message::Close(_) => {
                            return Err(AppError::Driver("ws server closed".into()));
                        }
                        _ => continue,
                    };

                    let resp: JsonRpcResponse = match serde_json::from_str(&text) {
                        Ok(r) => r,
                        Err(e) => {
                            debug!(printer_id, "moonraker: unparseable msg: {e}");
                            continue;
                        }
                    };

                    // Handle notifications (no id, has method).
                    if resp.id.is_none() {
                        if let Some(method) = &resp.method {
                            if method == "notify_status_update" {
                                if let Some(params) = &resp.params {
                                    if let Some(objects) = params.first() {
                                        let mut s = status.write().await;
                                        let before = (s.state.clone(), s.print_end, s.filament_runout());
                                        s.merge_update(objects);
                                        if let Some(want) = s.wants_plan() {
                                            Self::load_plan(printer_id, want, files, status);
                                        }
                                        let state_changed = before != (s.state.clone(), s.print_end, s.filament_runout());
                                        drop(s);

                                        // Throttled publish; state changes always go out
                                        // (the job engine needs every start/end).
                                        let now = Instant::now();
                                        if state_changed || now.duration_since(last_publish) >= min_interval {
                                            last_publish = now;
                                            let ps = status.read().await.to_printer_status();
                                            let _ = bus_tx.send(ServerEvent::PrinterStatus {
                                                printer_id,
                                                status: ps,
                                            });
                                        }
                                    }
                                }
                            } else if method == "notify_klippy_disconnected" {
                                let mut s = status.write().await;
                                s.state = PrinterState::Error;
                                // A restarted Klipper has nothing homed until it says so.
                                s.homed_axes = None;
                                s.gcode_position = None;
                                drop(s);
                                let ps = status.read().await.to_printer_status();
                                let _ = bus_tx.send(ServerEvent::PrinterStatus {
                                    printer_id,
                                    status: ps,
                                });
                            } else if method == "notify_spoolman_status_changed" {
                                let connected = resp.params.as_ref()
                                    .and_then(|p| p.first())
                                    .and_then(|o| o.get("spoolman_connected"))
                                    .and_then(|v| v.as_bool());
                                let mut caps = capabilities.write().await;
                                caps.get_or_insert_with(PrinterCapabilities::default).spoolman_connected = connected;
                                debug!(printer_id, ?connected, "moonraker: spoolman status changed");
                            } else if method == "notify_active_spool_set" {
                                let spool = resp.params.as_ref()
                                    .and_then(|p| p.first())
                                    .and_then(|o| o.get("spool_id"))
                                    .and_then(|v| v.as_i64());
                                let mut caps = capabilities.write().await;
                                let c = caps.get_or_insert_with(PrinterCapabilities::default);
                                if c.spoolman_spool_id != spool {
                                    c.spoolman_spool_id = spool;
                                    info!(printer_id, ?spool, "moonraker: active spool set");
                                    let _ = bus_tx.send(ServerEvent::SpoolLoaded { printer_id, tool: 0, spool_id: spool });
                                }
                            } else if method == "notify_klippy_ready" {
                                // Klippy came back (firmware restart, or Moonraker came up
                                // before Klippy): its subscriptions are gone, and the ones sent
                                // at connect may have failed with "Method not found". Ask again;
                                // the subscribe reply sets the real state.
                                info!(printer_id, "moonraker: klippy ready, re-subscribing");
                                ws_send_rpc(
                                    &mut ws_tx,
                                    subscribe_id,
                                    "printer.objects.subscribe",
                                    Some(json!({ "objects": subscription_objects() })),
                                )
                                .await?;
                                ws_send_rpc(&mut ws_tx, config_query_id, "printer.objects.query", Some(config_query_params())).await?;
                                ws_send_rpc(&mut ws_tx, macros_id, "printer.objects.list", None).await?;
                            } else if method == "notify_filelist_changed" {
                                let folder = capabilities.read().await.as_ref()
                                    .and_then(|c| c.shaketune.as_ref())
                                    .map(|s| s.result_folder.clone());
                                if let (Some(folder), Some(change)) = (folder, resp.params.as_ref().and_then(|p| p.first())) {
                                    if is_new_result(change, &folder) {
                                        let _ = bus_tx.send(ServerEvent::ShakeTuneChanged { printer_id });
                                    }
                                }
                            }
                        }
                        continue;
                    }

                    // Handle RPC responses.
                    let id = resp.id.unwrap_or(0);

                    if let Some(err) = resp.error {
                        if id == spoolman_id {
                            debug!(printer_id, msg = %err.message, "moonraker: no [spoolman] component");
                            let mut caps = capabilities.write().await;
                            caps.get_or_insert_with(PrinterCapabilities::default).spoolman_connected = None;
                            continue;
                        }
                        warn!(printer_id, id, code = err.code, msg = %err.message, "moonraker rpc error");
                        continue;
                    }

                    let result = match resp.result {
                        Some(r) => r,
                        None => continue,
                    };

                    if id == server_info_id {
                        // Extract klipper version, hostname.
                        let version = result.get("klippy_state")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_owned());
                        let hostname = result.get("hostname")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_owned());
                        let mut caps = capabilities.write().await;
                        let c = caps.get_or_insert_with(PrinterCapabilities::default);
                        c.hostname = hostname;
                        if let Some(v) = version {
                            debug!(printer_id, klippy_state = %v, "server.info");
                        }
                    } else if id == subscribe_id || id == sensor_subscribe_id {
                        // Initial status snapshot from subscribe response.
                        if let Some(status_obj) = result.get("status") {
                            let mut s = status.write().await;
                            s.merge_update(status_obj);
                            if let Some(want) = s.wants_plan() {
                                Self::load_plan(printer_id, want, files, status);
                            }
                            drop(s);
                            let ps = status.read().await.to_printer_status();
                            let _ = bus_tx.send(ServerEvent::PrinterStatus {
                                printer_id,
                                status: ps,
                            });
                        }
                    } else if id == config_query_id {
                        // Parse bed size + extruder count from config.
                        Self::parse_config_capabilities(&result, capabilities).await;
                        // Shake&Tune installed: look for results not copied yet.
                        if capabilities.read().await.as_ref().is_some_and(|c| c.shaketune.is_some()) {
                            let _ = bus_tx.send(ServerEvent::ShakeTuneChanged { printer_id });
                        }
                    } else if id == webcams_id {
                        // Parse webcam list.
                        Self::parse_webcams(&result, capabilities, http_base).await;
                    } else if id == macros_id {
                        // Parse macro names from printer.objects.list.
                        Self::parse_macros(&result, capabilities).await;
                        let sensors = filament_sensors(&result);
                        let lights = klipper_lights::light_objects(&result);
                        {
                            let mut st = status.write().await;
                            st.sensors.clear();
                            st.lights = lights
                                .iter()
                                .map(|l| (l.clone(), KlipperLight::default()))
                                .collect();
                        }
                        if !sensors.is_empty() || !lights.is_empty() {
                            ws_send_rpc(
                                &mut ws_tx,
                                sensor_subscribe_id,
                                "printer.objects.subscribe",
                                Some(json!({
                                    "objects": subscription_objects_with(&sensors, &lights)
                                })),
                            )
                            .await?;
                        }
                    } else if id == moonraker_config_id {
                        let url = spoolman_server_of(&result);
                        let mut caps = capabilities.write().await;
                        caps.get_or_insert_with(PrinterCapabilities::default).spoolman_url = url.clone();
                        debug!(printer_id, ?url, "moonraker: [spoolman] server");
                    } else if id == spoolman_id {
                        let connected = result.get("spoolman_connected").and_then(|v| v.as_bool());
                        let spool = result.get("spool_id").and_then(|v| v.as_i64());
                        let mut caps = capabilities.write().await;
                        let c = caps.get_or_insert_with(PrinterCapabilities::default);
                        c.spoolman_connected = connected;
                        c.spoolman_spool_id = spool;
                        info!(printer_id, ?connected, ?spool, "moonraker: [spoolman] link");
                    }
                }

                _ = shutdown_rx.changed() => {
                    info!(printer_id, "moonraker: shutdown signal received");
                    let _ = ws_tx.close().await;
                    return Ok(());
                }
            }
        }
    }

    async fn parse_config_capabilities(
        result: &Value,
        capabilities: &RwLock<Option<PrinterCapabilities>>,
    ) {
        let status = match result.get("status") {
            Some(s) => s,
            None => return,
        };

        let mut caps = capabilities.write().await;
        let c = caps.get_or_insert_with(PrinterCapabilities::default);

        // Bed size from toolhead axis limits.
        if let Some(toolhead) = status.get("toolhead") {
            if let Some(max) = toolhead.get("axis_maximum").and_then(|v| v.as_array()) {
                if max.len() >= 2 {
                    let x = max[0].as_f64().unwrap_or(0.0);
                    let y = max[1].as_f64().unwrap_or(0.0);
                    if x > 0.0 && y > 0.0 {
                        c.bed_size = Some((x, y));
                    }
                }
            }
        }

        // Extruder count + nozzle diameter from configfile.
        if let Some(configfile) = status.get("configfile") {
            if let Some(settings) = configfile.get("settings").and_then(|v| v.as_object()) {
                c.shaketune = Self::parse_shaketune(settings);
                let mut ext_count: u32 = 0;
                for key in settings.keys() {
                    if key == "extruder" || key.starts_with("extruder") {
                        let suffix = &key["extruder".len()..];
                        if suffix.is_empty() || suffix.chars().all(|c| c.is_ascii_digit()) {
                            ext_count += 1;
                        }
                    }
                }
                if ext_count > 0 {
                    c.extruder_count = ext_count;
                }
                // Nozzle diameter from the primary extruder.
                if let Some(nozzle) = settings
                    .get("extruder")
                    .and_then(|e| e.get("nozzle_diameter"))
                    .and_then(|v| v.as_f64())
                {
                    if nozzle > 0.0 {
                        c.nozzle_diameter = Some(nozzle);
                    }
                }
                if let Some(t) = settings
                    .get("extruder")
                    .and_then(|e| e.get("max_temp"))
                    .and_then(|v| v.as_f64())
                {
                    if t > 0.0 {
                        c.max_nozzle_temp = Some(t);
                    }
                }
            }
        }
    }

    /// `[shaketune]` from `configfile.settings`; None when not installed.
    fn parse_shaketune(settings: &serde_json::Map<String, Value>) -> Option<ShakeTuneCaps> {
        let s = settings.get("shaketune")?;
        // Klipper reports unset options with their defaults, but not for every
        // option in every version, so the defaults are repeated here.
        let flag =
            |key: &str, default: bool| s.get(key).and_then(Value::as_bool).unwrap_or(default);
        Some(ShakeTuneCaps {
            result_folder: s
                .get("result_folder")
                .and_then(Value::as_str)
                .unwrap_or("~/printer_data/config/ShakeTune_results")
                .to_owned(),
            number_of_results_to_keep: s
                .get("number_of_results_to_keep")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(10),
            keep_raw_data: flag("keep_raw_data", false),
            show_macros_in_webui: flag("show_macros_in_webui", true),
            max_freq: s.get("max_freq").and_then(Value::as_f64).unwrap_or(200.0),
            kinematics: settings
                .get("printer")
                .and_then(|p| p.get("kinematics"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            square_corner_velocity: settings
                .get("printer")
                .and_then(|p| p.get("square_corner_velocity"))
                .and_then(Value::as_f64),
        })
    }

    async fn parse_webcams(
        result: &Value,
        capabilities: &RwLock<Option<PrinterCapabilities>>,
        http_base: &str,
    ) {
        let webcams_arr = match result.get("webcams").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => return,
        };

        // Relative webcam URLs (e.g. /webcam/...) are served by the web frontend (nginx),
        // not Moonraker, so resolve them against scheme://host without Moonraker's port.
        let origin = {
            let s = http_base
                .replace("ws://", "http://")
                .replace("wss://", "https://");
            if let Some(pos) = s.find("://") {
                let after = &s[pos + 3..];
                let authority = after.split('/').next().unwrap_or(after);
                let host = match authority.rfind(':') {
                    Some(i) if !authority[i..].contains(']') => &authority[..i],
                    _ => authority,
                };
                format!("{}{}", &s[..pos + 3], host)
            } else {
                s
            }
        };

        let resolve = |raw: &str| -> String {
            if raw.starts_with("http://") || raw.starts_with("https://") {
                raw.to_owned()
            } else if raw.starts_with('/') {
                format!("{origin}{raw}")
            } else {
                raw.to_owned()
            }
        };

        let mut caps = capabilities.write().await;
        let c = caps.get_or_insert_with(PrinterCapabilities::default);
        c.webcams.clear();

        for wc in webcams_arr {
            let name = wc
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("default")
                .to_owned();
            let stream_url = wc.get("stream_url").and_then(|v| v.as_str()).map(resolve);
            let snapshot_url = wc.get("snapshot_url").and_then(|v| v.as_str()).map(resolve);
            c.webcams.push(WebcamInfo {
                name,
                stream_url,
                snapshot_url,
            });
        }
    }

    /// POST to a Moonraker endpoint (no body). Used for emergency_stop etc.
    async fn moonraker_post(&self, url: &str) -> Result<(), AppError> {
        self.http
            .post(url)
            .send()
            .await
            .map_err(|e| AppError::Driver(format!("http post: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Driver(format!("http rejected: {e}")))?;
        Ok(())
    }

    async fn parse_macros(result: &Value, capabilities: &RwLock<Option<PrinterCapabilities>>) {
        let objects = match result.get("objects").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => return,
        };

        let mut caps = capabilities.write().await;
        let c = caps.get_or_insert_with(PrinterCapabilities::default);
        c.macros.clear();

        for obj in objects {
            if let Some(name) = obj.as_str() {
                if let Some(macro_name) = name.strip_prefix("gcode_macro ") {
                    // Skip internal macros starting with underscore.
                    if !macro_name.starts_with('_') {
                        c.macros.push(macro_name.to_owned());
                    }
                }
            }
        }
        c.macros.sort();
    }
}

// ---------------------------------------------------------------------------
// PrinterDriver impl
// ---------------------------------------------------------------------------

#[async_trait]
impl PrinterDriver for MoonrakerDriver {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        let handle = self.spawn_loop();
        let mut task = self.task.lock().await;
        *task = Some(handle);

        // Wait briefly for initial data to arrive.
        tokio::time::sleep(Duration::from_secs(2)).await;

        let caps = self.capabilities.read().await;
        Ok(caps.clone().unwrap_or_default())
    }

    async fn disconnect(&self) -> Result<(), AppError> {
        let _ = self.shutdown_tx.send(true);
        let mut task = self.task.lock().await;
        if let Some(handle) = task.take() {
            let _ = handle.await;
        }
        Ok(())
    }

    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError> {
        let caps = self.capabilities.read().await;
        Ok(caps.clone().unwrap_or_default())
    }

    async fn send_command(&self, cmd: PrinterCommand) -> Result<(), AppError> {
        // Emergency stop uses its own Moonraker endpoint.
        if matches!(cmd, PrinterCommand::DialogAction { .. }) {
            return Err(AppError::NotImplemented(
                "printer dialogs are answered on Prusa printers only".into(),
            ));
        }
        if matches!(cmd, PrinterCommand::EmergencyStop) {
            let url = format!("{}/printer/emergency_stop", self.config.url);
            self.moonraker_post(&url).await?;
            return Ok(());
        }

        let gcode = match cmd {
            PrinterCommand::Pause => "PAUSE".to_owned(),
            PrinterCommand::Resume => "RESUME".to_owned(),
            PrinterCommand::Cancel => "CANCEL_PRINT".to_owned(),
            PrinterCommand::SetNozzleTemp { target } => format!("M104 S{target:.0}"),
            PrinterCommand::SetBedTemp { target } => format!("M140 S{target:.0}"),
            PrinterCommand::Home { axes } => {
                if axes.is_empty() {
                    "G28".to_owned()
                } else {
                    format!("G28 {}", axes.join(" ").to_uppercase())
                }
            }
            PrinterCommand::Jog { x, y, z, speed } => jog_gcode(x, y, z, speed),
            PrinterCommand::BabyStep { offset } => {
                format!("SET_GCODE_OFFSET Z_ADJUST={offset:.3} MOVE=1")
            }
            PrinterCommand::MotorsOff => "M84".to_owned(),
            PrinterCommand::Extrude { length, speed } => {
                // Relative extrude: switch to relative E, extrude, switch back.
                format!("M83\nG1 E{length:.1} F{speed:.0}\nM82")
            }
            // A light Foreman found in the object list, by its object name.
            PrinterCommand::SetLight {
                brightness,
                node: Some(node),
                color,
            } => {
                let known = self.status.read().await.lights.get(&node).cloned();
                if known.is_none() {
                    return Err(AppError::InvalidInput(format!(
                        "this printer has no light {node:?}"
                    )));
                }
                klipper_lights::gcode(&node, brightness, color.as_deref(), known.as_ref())?
            }
            PrinterCommand::SetLight { brightness, .. } => {
                let value = brightness.clamp(0.0, 1.0);
                format!("SET_PIN PIN=light VALUE={value:.2}")
            }
            PrinterCommand::Macro { name } => name,
            PrinterCommand::Gcode { command } => command,
            PrinterCommand::EmergencyStop => unreachable!(),
            PrinterCommand::SetSpeedLevel { .. } | PrinterCommand::SetFan { .. } => {
                return Err(AppError::NotImplemented(
                    "speed levels and named fans are Bambu commands".into(),
                ))
            }
            PrinterCommand::SetToolTemp { .. } | PrinterCommand::SetChamberTemp { .. } => {
                return Err(AppError::NotImplemented(
                    "per-nozzle and chamber targets are Bambu commands; use the console".into(),
                ))
            }
            PrinterCommand::DialogAction { .. } => {
                return Err(AppError::NotImplemented(
                    "screen dialogs are answered through Foreman Connect (Prusa)".into(),
                ))
            }
        };

        self.gcode_script_request(&gcode)
            .send()
            .await
            .map_err(|e| AppError::Driver(format!("command http: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Driver(format!("command rejected: {e}")))?;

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
        let url = format!("{}/printer/print/start", self.config.url);
        self.http
            .post(&url)
            .query(&[("filename", path)])
            .send()
            .await
            .map_err(|e| AppError::Driver(format!("start_print http: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Driver(format!("start_print rejected: {e}")))?;
        Ok(())
    }

    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(self.status.read().await.to_printer_status())
    }

    async fn set_active_spool(&self, tool: u32, spool_id: Option<i64>) -> Result<(), AppError> {
        if tool != 0 {
            return Err(AppError::InvalidInput(
                "Moonraker has one active spool; only tool 0 can be set".into(),
            ));
        }
        if self
            .capabilities
            .read()
            .await
            .as_ref()
            .and_then(|c| c.spoolman_connected)
            .is_none()
        {
            return Err(AppError::NotImplemented(
                "Moonraker has no [spoolman] section; add one to set the active spool".into(),
            ));
        }
        // `POST /server/spoolman/spool_id`: a body without `spool_id` clears it.
        let url = format!("{}/server/spoolman/spool_id", self.config.url);
        let body = match spool_id {
            Some(id) => serde_json::json!({ "spool_id": id }),
            None => serde_json::json!({}),
        };
        let mut req = self.http.post(&url).json(&body);
        if let Some(k) = self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
            req = req.header("X-Api-Key", k);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::Driver(format!("set active spool: {e}")))?
            .error_for_status()
            .map_err(|e| AppError::Driver(format!("set active spool rejected: {e}")))?;
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        let got = v
            .get("result")
            .unwrap_or(&v)
            .get("spool_id")
            .and_then(|x| x.as_i64());
        if got != spool_id {
            return Err(AppError::Driver(format!(
                "Moonraker answered spool_id {got:?}, expected {spool_id:?}"
            )));
        }
        let mut caps = self.capabilities.write().await;
        let c = caps.get_or_insert_with(PrinterCapabilities::default);
        if c.spoolman_spool_id != spool_id {
            c.spoolman_spool_id = spool_id;
            let _ = self.bus_tx.send(ServerEvent::SpoolLoaded {
                printer_id: self.config.printer_id,
                tool: 0,
                spool_id,
            });
        }
        Ok(())
    }

    fn storage(&self) -> Option<Arc<dyn PrinterStorage>> {
        Some(self.files.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jog_puts_each_command_on_its_own_line() {
        assert_eq!(
            jog_gcode(Some(10.0), None, None, None),
            "G91\nG1 X10.000\nG90"
        );
        assert_eq!(
            jog_gcode(None, Some(-1.0), Some(0.1), Some(3000.0)),
            "G91\nG1 Y-1.000 Z0.100 F3000\nG90"
        );
    }

    #[test]
    fn motion_is_the_gcode_position_and_the_homed_axes() {
        let mut s = CachedStatus::default();
        s.merge_update(&json!({"print_stats": {"state": "standby"}}));
        assert_eq!(s.to_printer_status().motion, None, "nothing reported yet");

        s.merge_update(&json!({
            "gcode_move": {"gcode_position": [1.0, 2.0, 3.0, 0.0], "absolute_coordinates": true},
            "toolhead": {"homed_axes": "xy"},
        }));
        let m = s.to_printer_status().motion.expect("motion");
        assert_eq!(m.position, [Some(1.0), Some(2.0), Some(3.0)]);
        assert_eq!(m.absolute, Some(true));
        assert_eq!(m.homed, Some([true, true, false]));

        // Updates carry only what changed; motors off empties `homed_axes`.
        s.merge_update(&json!({"toolhead": {"homed_axes": ""}}));
        let m = s.to_printer_status().motion.expect("motion");
        assert_eq!(m.homed, Some([false; 3]));
        assert_eq!(m.position, [Some(1.0), Some(2.0), Some(3.0)]);

        s.state = PrinterState::Offline;
        assert_eq!(s.to_printer_status().motion, None);
    }

    #[test]
    fn the_gcode_position_follows_a_running_print_only() {
        let mut c = CachedStatus::default();
        c.merge_update(&json!({
            "print_stats": {"state": "printing", "filename": "parts/a.gcode"},
            "virtual_sdcard": {"file_path": "/home/pi/gcodes/parts/a.gcode", "file_position": 4096},
            "motion_report": {"live_position": [10.0, 20.0, 1.2, 5.0]},
            "gcode_move": {"homing_origin": [0.0, 0.0, 0.2, 0.0]},
        }));
        let g = c.to_printer_status().gcode;
        assert!(
            matches!(&g, Some(g) if g.file == "parts/a.gcode" && g.position == 4096
            && matches!(g.xyz, Some((x, y, z)) if x == 10.0 && y == 20.0 && (z - 1.0).abs() < 1e-9))
        );
        c.merge_update(&json!({"print_stats": {"state": "complete"}}));
        assert!(c.to_printer_status().gcode.is_none());
    }

    #[test]
    fn progress_comes_from_the_file_once_it_is_read() {
        let gcode = b"; estimated printing time (normal mode) = 10m 0s\nM83\nG1 X90 E1 F600\n\
                      ; a line long enough for the parser to note where the next one starts\n\
                      G1 X100 E9\n; settings that are no print at all\n";
        let stats = Arc::new(gcode_stats::analyse(gcode));
        let second = gcode.windows(7).position(|w| w == b"G1 X100");
        let update = json!({
            "print_stats": {"state": "printing", "filename": "a.gcode"},
            "virtual_sdcard": {"progress": 0.4, "file_position": second},
        });
        let mut c = CachedStatus::default();
        c.merge_update(&update);
        let (no, file) = c.wants_plan().expect("a file to read");
        assert_eq!(file, "a.gcode");
        assert_eq!(c.wants_plan(), None, "asked once");
        assert_eq!(c.to_printer_status().progress, None, "being read");

        // The first move is behind it: nine tenths of the time, a tenth of the filament.
        c.set_plan(no, Some(Arc::clone(&stats)));
        let s = c.to_printer_status();
        assert!((s.progress.expect("progress") - 0.9).abs() < 0.02, "{s:?}");
        assert!((s.tool_progress[0] - 0.1).abs() < 0.02, "{s:?}");
        assert!(s.remaining_time.is_some_and(|t| t <= 72), "{s:?}");

        // Cancelled, with the file reset in the same breath: the filament share stays.
        c.merge_update(&json!({
            "print_stats": {"state": "cancelled"},
            "virtual_sdcard": {"progress": 0.0, "file_position": 0},
        }));
        let s = c.to_printer_status();
        assert!((s.tool_progress[0] - 0.1).abs() < 0.02, "{s:?}");
        assert_eq!((s.layer, s.remaining_time), (None, None));

        // The same file again is a new print; the old answer no longer counts.
        c.merge_update(&update);
        assert!(c.to_printer_status().tool_progress.is_empty());
        let (again, _) = c.wants_plan().expect("read again");
        c.set_plan(no, Some(stats));
        assert_eq!(c.to_printer_status().progress, None, "an old answer");
        c.set_plan(again, None);
        let p = c.to_printer_status().progress.expect("progress");
        assert!((p - 0.9).abs() < 0.02, "read before, so still known: {p}");

        // Never read at all: Klipper's own progress.
        let mut c = CachedStatus::default();
        c.merge_update(&update);
        let (no, _) = c.wants_plan().expect("a file to read");
        c.set_plan(no, None);
        assert_eq!(c.to_printer_status().progress, Some(0.4));
    }

    #[test]
    fn print_stats_end_states_are_told_apart() {
        let mut c = CachedStatus::default();
        c.merge_update(&json!({"print_stats": {"state": "printing", "filename": "a.gcode"}}));
        assert_eq!(c.state, PrinterState::Printing);
        assert_eq!(c.print_end, None);
        c.merge_update(&json!({"print_stats": {"state": "cancelled", "filament_used": 812.5}}));
        assert_eq!(c.state, PrinterState::Idle);
        assert_eq!(c.print_end, Some(PrintEnd::Cancelled));
        assert_eq!(c.to_printer_status().filament_used_mm, Some(812.5));
        c.merge_update(&json!({"print_stats": {"state": "complete"}}));
        assert_eq!(c.print_end, Some(PrintEnd::Complete));
        c.merge_update(&json!({"print_stats": {"state": "error", "message": "Move out of range"}}));
        assert_eq!(c.state, PrinterState::Error);
        let st = c.to_printer_status();
        assert_eq!(st.print_end, Some(PrintEnd::Error));
        assert_eq!(st.print_message.as_deref(), Some("Move out of range"));
        c.merge_update(&json!({"print_stats": {"state": "standby", "message": ""}}));
        assert_eq!(c.print_end, None);
        assert_eq!(c.print_message, None);
    }

    /// Homing or a long macro must not hit the client's 10 s default timeout.
    #[test]
    fn gcode_script_gets_the_long_timeout() {
        let (tx, _rx) = broadcast::channel(16);
        let d = MoonrakerDriver::new(
            MoonrakerConfig {
                printer_id: 1,
                url: "http://192.0.2.1:7125".into(),
                api_key: None,
            },
            Arc::new(tx),
        );
        let req = d.gcode_script_request("G28").build().expect("request");
        assert_eq!(req.timeout(), Some(&GCODE_SCRIPT_TIMEOUT));
        assert_eq!(GCODE_SCRIPT_TIMEOUT, Duration::from_secs(600));
        assert_eq!(req.url().path(), "/printer/gcode/script");
        assert_eq!(req.url().query(), Some("script=G28"));
    }

    #[test]
    fn filament_runout_only_while_paused_with_an_enabled_empty_sensor() {
        let list = json!({"objects": ["toolhead", "filament_motion_sensor runout_sensor",
                                      "filament_switch_sensor door", "gcode_macro PAUSE"]});
        let sensors = filament_sensors(&list);
        assert_eq!(sensors.len(), 2);
        let subscribed = subscription_objects_with(&sensors, &["neopixel case".to_owned()]);
        assert_eq!(subscribed["neopixel case"], json!(["color_data"]));
        assert!(subscribed.get("print_stats").is_some());
        assert!(subscribed.get("filament_switch_sensor door").is_some());

        let mut s = CachedStatus::default();
        s.merge_update(&json!({
            "print_stats": {"state": "printing"},
            "filament_motion_sensor runout_sensor": {"filament_detected": false, "enabled": true},
        }));
        assert_eq!(s.to_printer_status().filament_runout, None, "printing");
        s.merge_update(&json!({"print_stats": {"state": "paused"}}));
        assert_eq!(
            s.to_printer_status().filament_runout.as_deref(),
            Some("runout_sensor")
        );
        s.merge_update(&json!({"filament_motion_sensor runout_sensor": {"enabled": false}}));
        assert_eq!(s.to_printer_status().filament_runout, None, "disabled");
        s.merge_update(&json!({"filament_motion_sensor runout_sensor":
            {"enabled": true, "filament_detected": true}}));
        assert_eq!(s.to_printer_status().filament_runout, None, "filament back");
    }

    /// Fake Moonraker: the first subscribe fails (Klippy not up yet), then Klippy
    /// reports ready. The driver must subscribe again and pick up the live state.
    #[tokio::test]
    async fn klippy_ready_re_subscribes() {
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let ws = tokio_tungstenite::accept_async(tcp)
                .await
                .expect("ws handshake");
            let (mut tx, mut rx) = ws.split();
            let mut subscribes = 0;
            while let Some(Ok(msg)) = rx.next().await {
                let Message::Text(text) = msg else { continue };
                let req: Value = serde_json::from_str(&text).expect("json");
                if req["method"] != "printer.objects.subscribe" {
                    continue;
                }
                subscribes += 1;
                let id = req["id"].clone();
                let replies = if subscribes == 1 {
                    vec![
                        json!({"jsonrpc": "2.0", "id": id,
                               "error": {"code": -32601, "message": "Method not found"}}),
                        json!({"jsonrpc": "2.0", "method": "notify_klippy_ready"}),
                    ]
                } else {
                    vec![
                        json!({"jsonrpc": "2.0", "id": id, "result": {"eventtime": 1.0,
                        "status": {"print_stats": {"state": "printing", "filename": "a.gcode"}}}}),
                    ]
                };
                for r in replies {
                    tx.send(Message::Text(r.to_string().into()))
                        .await
                        .expect("send");
                }
            }
            subscribes
        });

        let (btx, _brx) = broadcast::channel(64);
        let d = MoonrakerDriver::new(
            MoonrakerConfig {
                printer_id: 1,
                url: format!("http://127.0.0.1:{port}"),
                api_key: None,
            },
            Arc::new(btx),
        );
        d.connect().await.expect("connect");
        let mut state = PrinterState::Offline;
        for _ in 0..50 {
            state = d.current_status().await.expect("status").state;
            if state == PrinterState::Printing {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        d.disconnect().await.expect("disconnect");
        assert_eq!(
            state,
            PrinterState::Printing,
            "no live state after klippy ready"
        );
        assert_eq!(
            server.await.expect("server"),
            2,
            "expected exactly one re-subscribe"
        );
    }

    /// A path switch disconnects the driver on a dead address; that must not wait out the TCP connect.
    #[tokio::test]
    async fn disconnect_does_not_wait_for_a_hanging_connect() {
        let (tx, _rx) = broadcast::channel(16);
        let d = MoonrakerDriver::new(
            MoonrakerConfig {
                printer_id: 1,
                url: "http://192.0.2.1".into(),
                api_key: None,
            },
            Arc::new(tx),
        );
        d.connect().await.expect("connect");
        tokio::time::timeout(Duration::from_secs(3), d.disconnect())
            .await
            .expect("disconnect hung on the dead address")
            .expect("disconnect");
    }

    #[tokio::test]
    async fn relative_webcam_urls_use_frontend_origin() {
        let caps = RwLock::new(None);
        let result = serde_json::json!({ "webcams": [
            { "name": "cam", "stream_url": "/webcam/?action=stream",
              "snapshot_url": "/webcam/?action=snapshot" },
            { "name": "abs", "snapshot_url": "http://cam.local:8080/snap" }
        ]});
        MoonrakerDriver::parse_webcams(&result, &caps, "http://10.0.0.177:7125").await;
        let c = caps.read().await;
        let w = &c.as_ref().expect("caps").webcams;
        assert_eq!(
            w[0].snapshot_url.as_deref(),
            Some("http://10.0.0.177/webcam/?action=snapshot")
        );
        assert_eq!(
            w[0].stream_url.as_deref(),
            Some("http://10.0.0.177/webcam/?action=stream")
        );
        assert_eq!(
            w[1].snapshot_url.as_deref(),
            Some("http://cam.local:8080/snap")
        );
    }
}
