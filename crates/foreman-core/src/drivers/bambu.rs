//! Bambu Lab LAN MQTT driver.
//!
//! Connects via MQTT over TLS (port 8883), user `bblp`, password = LAN access
//! code.  Subscribes to `device/<serial>/report`, sends `pushall` on connect,
//! and merges partial status reports into a full `PrinterStatus`.
//!
//! TLS: TOFU cert pinning. First connect stores the cert SHA-256 fingerprint
//! in the DB (printer row); later connects must match; on mismatch the driver
//! refuses and publishes `printer.connection` with reason "certificate changed".
//!
//! FTPS: implicit TLS on port 990, same cert pinning. File list/upload/delete
//! on the SD card.
//!
//! Camera: A1/P1 JPEG stream discovery — logged for proxy wiring.
//!
//! Reference sources (read, not copied):
//! - OpenBambuAPI: github.com/Doridian/OpenBambuAPI/blob/main/mqtt.md
//! - Bambu wiki: wiki.bambulab.com/en/knowledge-sharing/developer-resources
//! - ha-bambulab: github.com/greghesp/ha-bambulab (Home Assistant integration)

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS, TlsConfiguration, Transport};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex, RwLock};
use tracing::{debug, error, info, warn};

use crate::driver::{
    AmsSlotSetting, PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile, StartOptions,
};
use crate::drivers::bambu_control as ctl;
use crate::error::AppError;
use crate::events::{
    AmsTray, AmsUnitReading, ConnectionEvent, ConnectionEventKind, FanSpeeds, HmsCode,
    LightReading, MachineReadings, Motion, NozzleReading, PrintEnd, PrinterState, PrinterStatus,
    ServerEvent, TempReading, TrayIdentity,
};

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

/// Configuration for a Bambu LAN driver instance.
#[derive(Debug, Clone)]
pub struct BambuConfig {
    /// Printer database ID.
    pub printer_id: i64,
    /// Printer IP address or hostname.
    pub host: String,
    /// Device serial number (topic prefix).
    pub serial: String,
    /// LAN access code (8-digit).
    pub access_code: String,
    /// Stored TLS cert fingerprint (None = first connect, TOFU pin).
    pub tls_fingerprint: Option<String>,
    /// Database pool for persisting the fingerprint on first connect.
    pub pool: SqlitePool,
    /// The firmware version stored from the last connection (docs/12: control needs
    /// proof; the driver re-reads it from `get_version` on every connect).
    pub firmware: Option<String>,
    /// The owner ticked "LAN Developer Mode" on the printer.
    pub developer_mode: bool,
}

/// Requests published and not yet answered, by `sequence_id`.
type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<ctl::CmdReply>>>>;

/// How long a published command waits for the printer's echo.
const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

/// Largest MQTT packet accepted (same as the cloud path).
const MAX_PACKET: usize = 512 * 1024;

/// How long a start with no echo waits for the printer to leave IDLE.
const JOB_START_TIMEOUT: Duration = Duration::from_secs(90);

/// Wait until `gcode_state` is PREPARE, SLICING or RUNNING; `false` after `timeout`.
async fn wait_job_started(
    status: &RwLock<CachedStatus>,
    timeout: Duration,
    poll: Duration,
) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if ctl::job_started(status.read().await.gcode_state.as_deref()) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(poll).await;
    }
}

/// A command waiting for the connection loop to publish it.
struct Outbound {
    payload: Value,
    qos1: bool,
    done: oneshot::Sender<Result<(), AppError>>,
}

// ---------------------------------------------------------------------------
// Serial → model mapping
// ---------------------------------------------------------------------------

/// TCP + TLS + CONNACK budget. rumqttc's default (5 s) is too tight for a printer on
/// Wi-Fi with power save (the A1 answers ping in ~2 s) and for a debug build's TLS.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn network_options() -> rumqttc::NetworkOptions {
    let mut n = rumqttc::NetworkOptions::new();
    n.set_connection_timeout(CONNECT_TIMEOUT.as_secs());
    n
}

/// Capabilities the serial number alone tells (model, bed, enclosure, max temp).
pub(crate) fn caps_from_serial(serial: &str, c: &mut PrinterCapabilities) {
    let model = model_from_serial(serial);
    c.printer_model = model.map(|s| s.to_owned());
    if let Some(m) = model {
        c.bed_size = bed_size_from_model(m);
        c.enclosed = enclosed_from_model(m);
        c.max_nozzle_temp = max_nozzle_temp_from_model(m);
    }
    c.extruder_count = 1;
}

/// `host` or `host:port` → (host, port). Port defaults to 8883 (Bambu LAN MQTT).
pub fn mqtt_host_port(host: &str) -> (String, u16) {
    let h = host.trim();
    let h = h
        .strip_prefix("mqtts://")
        .or_else(|| h.strip_prefix("mqtt://"))
        .unwrap_or(h);
    match h.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') => match port.parse() {
            Ok(p) => (name.to_owned(), p),
            Err(_) => (h.to_owned(), 8883),
        },
        _ => (h.to_owned(), 8883),
    }
}

/// Derive printer model from serial number prefix. Table as in ha-bambulab's
/// `const.py` (SERIAL_PREFIX); checked against the owner's printers: the A1 is `039`
/// and both P1Ss are `01P`.
pub fn model_from_serial(serial: &str) -> Option<&'static str> {
    match serial.get(..3)? {
        "00M" => Some("X1 Carbon"),
        "00W" => Some("X1"),
        "03W" => Some("X1E"),
        "01S" => Some("P1P"),
        "01P" => Some("P1S"),
        "030" => Some("A1 Mini"),
        "039" => Some("A1"),
        // Seen on the owner's X2D (get_version: "Bambu Lab X2D"), 2026-12-17.
        "20P" => Some("X2D"),
        _ => None,
    }
}

/// Derive bed size from model.
fn bed_size_from_model(model: &str) -> Option<(f64, f64)> {
    match model {
        "X1 Carbon" | "X1" | "X1E" | "P1P" | "P1S" => Some((256.0, 256.0)),
        "A1" => Some((256.0, 256.0)),
        "A1 Mini" => Some((180.0, 180.0)),
        _ => None,
    }
}

/// Is the model's build chamber enclosed? (A1 / A1 Mini / P1P are open-frame.)
fn enclosed_from_model(model: &str) -> Option<bool> {
    match model {
        "X1 Carbon" | "X1" | "X1E" | "P1S" | "X2D" => Some(true),
        "A1" | "A1 Mini" | "P1P" => Some(false),
        _ => None,
    }
}

/// Highest nozzle temperature by model, °C.
fn max_nozzle_temp_from_model(model: &str) -> Option<f64> {
    match model {
        "X1E" => Some(320.0),
        "X1 Carbon" | "X1" | "P1P" | "P1S" | "A1" | "A1 Mini" => Some(300.0),
        _ => None,
    }
}

/// `print_error` Bambu reports when the user cancels a print (0x0300400C,
/// "printing was cancelled").
const BAMBU_CANCELLED: u64 = 0x0300_400C;

// ---------------------------------------------------------------------------
// Fan speed normalisation
// ---------------------------------------------------------------------------

/// Bambu reports fan speeds as string values 0–15, mapping to 0–100%.
fn parse_fan_percent(val: &Value) -> Option<u8> {
    let raw = match val {
        Value::String(s) => s.parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    // Map 0–15 → 0–100%.
    let pct = ((raw / 15.0) * 100.0).round().clamp(0.0, 100.0) as u8;
    Some(pct)
}

// ---------------------------------------------------------------------------
// Cached state
// ---------------------------------------------------------------------------

/// The merged printer state. LAN and cloud reports have the same shape, so both
/// paths feed this one parser ([`CachedStatus::merge_report`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct CachedStatus {
    state: PrinterState,
    /// A report carried `gcode_state`. Until then `state` is only the default:
    /// P1/A1 send deltas, so a subscriber that can't ask for `pushall` (cloud)
    /// may not know whether the printer is printing.
    pub(crate) state_known: bool,
    /// The raw `gcode_state` of the last report that carried one.
    gcode_state: Option<String>,
    nozzle_actual: f64,
    nozzle_target: f64,
    bed_actual: f64,
    bed_target: f64,
    progress: f64,
    filename: Option<String>,
    layer: Option<u32>,
    total_layers: Option<u32>,
    remaining_time: Option<u32>,
    fans: FanSpeeds,
    ams_trays: Vec<AmsTray>,
    tray_identity: Vec<TrayIdentity>,
    /// The merged raw fields of every AMS tray heard of, by global slot.
    ams_raw: BTreeMap<u32, serde_json::Map<String, Value>>,
    /// `tray_exist_bits` / `tray_reading_bits` (bit = global slot) and `ams_exist_bits`
    /// (bit = unit), as last reported.
    tray_exist: Option<u64>,
    tray_reading: Option<u64>,
    ams_exist: Option<u64>,
    /// An AMS Lite (A1, A1 Mini): no RFID reader, so no remaining %.
    ams_lite: bool,
    /// The light the printer reports (`lights_report`): `chamber_light` or `work_light`.
    light_node: Option<String>,
    hms_codes: Vec<HmsCode>,
    /// X, Y, Z homed, from `home_flag`.
    homed: Option<[bool; 3]>,
    print_end: Option<PrintEnd>,
    /// Last non-zero `print_error` code.
    print_error: Option<u64>,
    // Capabilities extracted from reports.
    nozzle_diameter: Option<f64>,
    has_camera: Option<bool>,
    has_xcam: bool,
    ams_count: u32,
    // Camera info extracted from ipcam report.
    camera_resolution: Option<String>,
    /// The camera is an RTSPS H.264 stream (`ipcam.rtsp_url`), not JPEG on 6000.
    rtsp: bool,
    /// Per-nozzle readings from `device.extruder` / `device.nozzle` (X2D, H2D), by index.
    nozzles: BTreeMap<u32, NozzleReading>,
    /// Chamber: `device.ctc` (packed) or `chamber_temper` (X1).
    chamber: Option<TempReading>,
    /// An X1: its top-level `chamber_temper` is a real sensor.
    chamber_sensor: bool,
    /// AMS climate, by unit.
    ams_climate: BTreeMap<u32, AmsUnitReading>,
    /// External spool holders the printer listed in `vir_slot` (254, 255).
    external_slots: std::collections::BTreeSet<u32>,
    /// `lights_report`: node → mode.
    lights: BTreeMap<String, String>,
}

/// Bambu's packed temperature: low 16 bits now, high 16 bits target.
fn unpack_temp(v: &Value) -> Option<TempReading> {
    let n = v.as_u64()?;
    Some(TempReading {
        actual: (n & 0xFFFF) as f64,
        target: ((n >> 16) & 0xFFFF) as f64,
    })
}

/// A number that may come as a JSON number or a string.
fn num(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

impl CachedStatus {
    pub(crate) fn to_printer_status(&self) -> PrinterStatus {
        PrinterStatus {
            state: self.state.clone(),
            // A multi-nozzle printer's top-level nozzle fields follow the active nozzle,
            // so read it from its own entry.
            nozzle: Some(
                self.nozzles
                    .values()
                    .find(|n| n.active)
                    .map(|n| TempReading {
                        actual: n.actual,
                        target: n.target,
                    })
                    .unwrap_or(TempReading {
                        actual: self.nozzle_actual,
                        target: self.nozzle_target,
                    }),
            ),
            bed: Some(TempReading {
                actual: self.bed_actual,
                target: self.bed_target,
            }),
            progress: Some(self.progress),
            filename: self.filename.clone(),
            print_duration: None,
            display_message: None,
            layer: self.layer,
            total_layers: self.total_layers,
            remaining_time: self.remaining_time,
            fans: Some(self.fans.clone()),
            ams_trays: self
                .ams_trays
                .iter()
                .cloned()
                .map(|mut t| {
                    if self.ams_lite || is_external(t.slot) {
                        t.remaining = None;
                    }
                    t
                })
                .collect(),
            tray_identity: self.tray_identity.clone(),
            hms_codes: self.hms_codes.clone(),
            print_end: self.print_end,
            // The printer's cancel code is a confirmation, not an error: `print_end`
            // says cancelled, so no error text goes on the status or the job.
            print_message: self
                .print_error
                .filter(|c| *c != BAMBU_CANCELLED)
                .map(|c| format!("print_error {c:#010X}")),
            filament_used_mm: None,
            tool_estimates_mm: Vec::new(),
            print_end_guessed: false,
            waiting_at_printer: false,
            filament_runout: None,
            tool_used_mm: Vec::new(),
            tool_progress: Vec::new(),
            streamed_by_foreman: false,
            dialog: None,
            printer_material: None,
            gcode: None,
            // Bambu reports what is homed, never where the head is.
            motion: self
                .homed
                .filter(|_| self.state != PrinterState::Offline)
                .map(|homed| {
                    Box::new(Motion {
                        position: [None; 3],
                        absolute: None,
                        homed: Some(homed),
                    })
                }),
            machine: self.machine_readings().map(Box::new),
        }
    }

    /// Nozzles (when more than one), chamber and AMS climate; None if none reported.
    fn machine_readings(&self) -> Option<MachineReadings> {
        let m = MachineReadings {
            nozzles: if self.nozzles.len() > 1 {
                self.nozzles.values().cloned().collect()
            } else {
                Vec::new()
            },
            chamber: self.chamber.clone(),
            ams_units: self.ams_climate.values().cloned().collect(),
            external_slots: self.external_slots.iter().copied().collect(),
            lights: self
                .lights
                .iter()
                .map(|(node, mode)| LightReading {
                    label: match node.as_str() {
                        "chamber_light" => "Chamber light".to_owned(),
                        "work_light" => "Work light".to_owned(),
                        other => other.replace('_', " "),
                    },
                    node: node.clone(),
                    mode: mode.clone(),
                    ..Default::default()
                })
                .collect(),
        };
        (m != MachineReadings::default()).then_some(m)
    }

    /// The `device` block of newer firmware (X2D, H2D): per-nozzle and chamber
    /// temperatures, packed, and each nozzle's size and type. ha-bambulab
    /// `pybambu/models.py` reads it the same way.
    fn merge_device(&mut self, device: &Value) {
        if let Some(t) = device.pointer("/bed/info/temp").and_then(unpack_temp) {
            self.bed_actual = t.actual;
            self.bed_target = t.target;
        }
        if let Some(t) = device.pointer("/ctc/info/temp").and_then(unpack_temp) {
            self.chamber = Some(t);
        }
        let extruder = device.get("extruder");
        // `extruder.state`: low 4 bits the nozzle count, the next 4 the active one.
        let active = extruder
            .and_then(|e| e.get("state"))
            .and_then(Value::as_u64)
            .map(|s| ((s >> 4) & 0xF) as u32);
        for e in extruder
            .and_then(|e| e.get("info"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(index) = e.get("id").and_then(Value::as_u64).map(|i| i as u32) else {
                continue;
            };
            let n = self.nozzles.entry(index).or_insert_with(|| NozzleReading {
                index,
                label: match index {
                    0 => "Right".to_owned(),
                    1 => "Left".to_owned(),
                    i => format!("Nozzle {}", i + 1),
                },
                ..Default::default()
            });
            if let Some(t) = e.get("temp").and_then(unpack_temp) {
                n.actual = t.actual;
                n.target = t.target;
            }
        }
        if let Some(a) = active {
            for n in self.nozzles.values_mut() {
                n.active = n.index == a;
            }
        }
        for info in device
            .pointer("/nozzle/info")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(index) = info.get("id").and_then(Value::as_u64).map(|i| i as u32) else {
                continue;
            };
            if let Some(n) = self.nozzles.get_mut(&index) {
                n.diameter = num(info.get("diameter")).or(n.diameter);
                if let Some(k) = info.get("type").and_then(Value::as_str) {
                    n.kind = Some(k.to_owned()).filter(|k| !k.is_empty());
                }
            }
        }
    }

    /// An AMS unit's climate: `humidity_raw` (%), `humidity` (level), `temp`,
    /// `dry_time` (minutes left). Fields absent from a delta stay as they were.
    fn merge_ams_climate(&mut self, unit_id: u32, unit: &Value) {
        let c = self
            .ams_climate
            .entry(unit_id)
            .or_insert_with(|| AmsUnitReading {
                unit: unit_id,
                ..Default::default()
            });
        if let Some(h) = num(unit.get("humidity_raw")).filter(|h| (1.0..=100.0).contains(h)) {
            c.humidity = Some(h as u8);
        }
        if let Some(h) = num(unit.get("humidity")).filter(|h| (1.0..=5.0).contains(h)) {
            c.humidity_level = Some(h as u8);
        }
        if let Some(t) = num(unit.get("temp")).filter(|t| (0.0..=100.0).contains(t)) {
            c.temp = Some(t);
        }
        if let Some(d) = num(unit.get("dry_time")).filter(|d| *d >= 0.0) {
            c.drying_minutes_left = Some(d as u32);
        }
        if *c
            == (AmsUnitReading {
                unit: unit_id,
                ..Default::default()
            })
        {
            self.ams_climate.remove(&unit_id);
        }
    }

    /// Which printer this is: decides what its AMS can tell.
    pub(crate) fn set_serial(&mut self, serial: &str) {
        self.ams_lite = matches!(model_from_serial(serial), Some("A1" | "A1 Mini"));
        self.chamber_sensor = matches!(model_from_serial(serial), Some("X1 Carbon" | "X1" | "X1E"));
    }

    /// Take the print state from a status another path reported (the printer's
    /// last known status), for a subscriber that has not seen `gcode_state` yet.
    /// Later deltas move it on as usual.
    pub(crate) fn seed_state(&mut self, st: &PrinterStatus) {
        self.state = st.state.clone();
        self.print_end = st.print_end;
        if self.filename.is_none() {
            self.filename = st.filename.clone();
        }
        if let Some(p) = st.progress {
            self.progress = p;
        }
        self.layer = self.layer.or(st.layer);
        self.total_layers = self.total_layers.or(st.total_layers);
        self.remaining_time = self.remaining_time.or(st.remaining_time);
        self.state_known = true;
    }

    /// Fill the capabilities a report can tell (nozzle, AMS size, camera).
    pub(crate) fn update_caps(&self, c: &mut PrinterCapabilities) {
        if let Some(d) = self.nozzle_diameter {
            c.nozzle_diameter = Some(d);
        }
        if self.ams_count > 0 {
            c.ams_slot_count = Some(self.ams_count * 4);
        }
        if self.has_camera == Some(true) {
            c.camera_type = Some(
                if self.rtsp {
                    "rtsp"
                } else if self.has_xcam {
                    "ai"
                } else {
                    "basic"
                }
                .to_owned(),
            );
        }
    }

    /// Merge a partial `print` report payload into this cached status.
    pub(crate) fn merge_report(&mut self, print: &Value) {
        // HMS error codes — parse before gcode_state so FAILED can check them.
        if let Some(hms) = print.get("hms").and_then(|v| v.as_array()) {
            self.hms_codes = hms
                .iter()
                .filter_map(|entry| {
                    let attr = entry.get("attr").and_then(|v| v.as_u64())? as u32;
                    let code = entry.get("code").and_then(|v| v.as_u64())? as u32;
                    Some(HmsCode { attr, code })
                })
                .collect();
        }

        if let Some(code) = print.get("print_error").and_then(|v| v.as_u64()) {
            self.print_error = (code != 0).then_some(code);
        }

        // Bits 0–2 are X, Y, Z homed, as Bambu Studio reads them; 0 means the printer
        // doesn't say (Studio's rule too).
        if let Some(flag) = print.get("home_flag").and_then(Value::as_i64) {
            self.homed = (flag != 0).then(|| [0, 1, 2].map(|bit| flag >> bit & 1 == 1));
        }

        // State.  "FAILED" is the stale gcode_state after a print failure;
        // it does NOT mean the printer is currently faulted.  Only treat it
        // as Error when there are active HMS codes.
        if let Some(s) = print.get("gcode_state").and_then(|v| v.as_str()) {
            self.state_known = true;
            self.gcode_state = Some(s.to_string());
            self.state = match s {
                "RUNNING" | "PREPARE" => PrinterState::Printing,
                "PAUSE" => PrinterState::Paused,
                "FINISH" | "IDLE" | "CREATED" | "SLICING" => PrinterState::Idle,
                "FAILED" if self.hms_codes.is_empty() => PrinterState::Idle,
                "FAILED" => PrinterState::Error,
                _ => self.state.clone(),
            };
            self.print_end = match s {
                "FINISH" => Some(PrintEnd::Complete),
                // A user cancel ends as FAILED with print_error 0x0300400C.
                "FAILED" if self.print_error == Some(BAMBU_CANCELLED) => Some(PrintEnd::Cancelled),
                "FAILED" => Some(PrintEnd::Error),
                "RUNNING" | "PREPARE" | "PAUSE" => None,
                _ => self.print_end,
            };
        } else if self.print_end == Some(PrintEnd::Error)
            && self.print_error == Some(BAMBU_CANCELLED)
        {
            // print_error can arrive after the FAILED state.
            self.print_end = Some(PrintEnd::Cancelled);
        }

        // Temperatures.
        if let Some(t) = print.get("nozzle_temper").and_then(|v| v.as_f64()) {
            self.nozzle_actual = t;
        }
        if let Some(t) = print.get("nozzle_target_temper").and_then(|v| v.as_f64()) {
            self.nozzle_target = t;
        }
        if let Some(t) = print.get("bed_temper").and_then(|v| v.as_f64()) {
            self.bed_actual = t;
        }
        if let Some(t) = print.get("bed_target_temper").and_then(|v| v.as_f64()) {
            self.bed_target = t;
        }
        // X1: the chamber at the top level (no target). Newer firmware: `device.ctc`.
        // P1 / A1 send the field too, but have no chamber sensor.
        if let Some(t) = print
            .get("chamber_temper")
            .and_then(Value::as_f64)
            .filter(|_| self.chamber_sensor)
        {
            self.chamber = Some(TempReading {
                actual: t,
                target: 0.0,
            });
        }
        if let Some(device) = print.get("device") {
            self.merge_device(device);
        }

        // Progress.
        if let Some(p) = print.get("mc_percent").and_then(|v| v.as_u64()) {
            self.progress = p as f64 / 100.0;
        }

        // File.
        if let Some(f) = print.get("gcode_file").and_then(|v| v.as_str()) {
            self.filename = if f.is_empty() {
                None
            } else {
                Some(f.to_owned())
            };
        } else if let Some(f) = print.get("subtask_name").and_then(|v| v.as_str()) {
            if !f.is_empty() {
                self.filename = Some(f.to_owned());
            }
        }

        // Layers.
        if let Some(l) = print.get("layer_num").and_then(|v| v.as_u64()) {
            self.layer = Some(l as u32);
        }
        if let Some(l) = print.get("total_layer_num").and_then(|v| v.as_u64()) {
            self.total_layers = Some(l as u32);
        }

        // Remaining time.
        if let Some(t) = print.get("mc_remaining_time").and_then(|v| v.as_u64()) {
            self.remaining_time = Some(t as u32);
        }

        // Fans.
        if let Some(v) = print.get("cooling_fan_speed") {
            self.fans.part_fan = parse_fan_percent(v);
        }
        if let Some(v) = print.get("big_fan1_speed") {
            self.fans.aux_fan = parse_fan_percent(v);
        }
        if let Some(v) = print.get("big_fan2_speed") {
            self.fans.chamber_fan = parse_fan_percent(v);
        }
        if let Some(v) = print.get("heatbreak_fan_speed") {
            self.fans.heatbreak_fan = parse_fan_percent(v);
        }

        // AMS.
        if let Some(ams) = print.get("ams") {
            self.merge_ams(ams);
        }
        // The external spool holder is its own object at the top of the report.
        if let Some(list) = print.get("vir_slot") {
            self.merge_vir_slots(list);
        }
        if let Some(vt) = print.get("vt_tray") {
            self.merge_vt_tray(vt);
        }

        // Lights: control the one the printer has (A1: chamber_light in its report).
        if let Some(l) = print.get("lights_report").and_then(|v| v.as_array()) {
            self.light_node = l
                .iter()
                .find_map(|x| x.get("node").and_then(|n| n.as_str()))
                .map(str::to_owned);
            // Every light and its mode (`on`, `off`, `flashing`), for the UI.
            for x in l {
                let (Some(node), Some(mode)) = (
                    x.get("node").and_then(Value::as_str),
                    x.get("mode").and_then(Value::as_str),
                ) else {
                    continue;
                };
                self.lights.insert(node.to_owned(), mode.to_owned());
            }
        }

        // (HMS error codes are parsed at the top of merge_report.)

        // Nozzle diameter.
        if let Some(d) = print.get("nozzle_diameter").and_then(|v| v.as_str()) {
            if let Ok(f) = d.parse::<f64>() {
                self.nozzle_diameter = Some(f);
            }
        }

        // Camera detection.
        if let Some(ipcam) = print.get("ipcam") {
            if let Some(dev) = ipcam.get("ipcam_dev").and_then(|v| v.as_str()) {
                self.has_camera = Some(dev == "1");
            }
            if let Some(res) = ipcam.get("resolution").and_then(|v| v.as_str()) {
                self.camera_resolution = Some(res.to_owned());
            }
            // X1 / X2D / H2D: H.264 over RTSPS on 322 ("disable" when LAN live view is off).
            if let Some(url) = ipcam.get("rtsp_url").and_then(Value::as_str) {
                self.rtsp = url.starts_with("rtsps://");
            }
        }
        if let Some(xcam) = print.get("xcam") {
            if xcam.is_object() && xcam.as_object().is_some_and(|m| !m.is_empty()) {
                self.has_xcam = true;
            }
        }
    }

    /// Merge an `ams` report. P1 / A1 send deltas: a unit or slot that isn't in one is
    /// unchanged, and a tray object may carry only the fields that changed.
    fn merge_ams(&mut self, ams: &Value) {
        if let Some(b) = hex_bits(ams.get("tray_exist_bits")) {
            self.tray_exist = Some(b);
        }
        if let Some(b) = hex_bits(ams.get("tray_reading_bits")) {
            self.tray_reading = Some(b);
        }
        if let Some(b) = hex_bits(ams.get("ams_exist_bits")) {
            self.ams_exist = Some(b);
        }
        let mut unit_count: u32 = 0;
        for unit in ams
            .get("ams")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let unit_id = id_of(unit);
            unit_count = unit_count.max(unit_id + 1);
            self.merge_ams_climate(unit_id, unit);
            for tray in unit
                .get("tray")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let slot = unit_id * 4 + id_of(tray);
                let Some(fields) = tray.as_object() else {
                    continue;
                };
                let kept = self.ams_raw.entry(slot).or_default();
                // Only an "id": the slot is empty, or loaded with nothing set.
                if fields.len() <= 1 {
                    kept.clear();
                }
                kept.extend(fields.clone());
            }
        }
        // A slot whose exist bit is off holds nothing: forget what was in it.
        let exist = self.tray_exist;
        for (&slot, tray) in self.ams_raw.iter_mut() {
            if bit(exist, slot) == Some(false) {
                tray.retain(|k, _| k == "id");
            }
        }
        self.publish_trays();
        // `ams.vt_tray` (some firmwares nest it) counts as the external spool too.
        if let Some(vt) = ams.get("vt_tray") {
            self.merge_vt_tray(vt);
        }
        match self.ams_exist {
            Some(b) => self.ams_count = u64::BITS - b.leading_zeros(),
            None => self.ams_count = self.ams_count.max(unit_count),
        }
    }

    /// Rebuild the published trays from the merged raw ones.
    fn publish_trays(&mut self) {
        let before_trays = std::mem::take(&mut self.ams_trays);
        let before_ids = std::mem::take(&mut self.tray_identity);
        for (&slot, raw) in &self.ams_raw {
            // While the AMS is reading a slot it reports half a tray: keep what we had.
            if bit(self.tray_reading, slot) == Some(true) {
                self.ams_trays
                    .extend(before_trays.iter().filter(|t| t.slot == slot).cloned());
                self.tray_identity
                    .extend(before_ids.iter().filter(|i| i.slot == slot).cloned());
                continue;
            }
            // Half a tray (a delta on a slot never reported whole): unknown, not empty.
            if raw.len() > 1 && !raw.contains_key("tray_type") {
                continue;
            }
            let material = text(raw, "tray_type");
            let loaded = bit(self.tray_exist, slot).unwrap_or(material.is_some());
            let Some(material) = material.filter(|_| loaded) else {
                self.tray_identity.push(TrayIdentity {
                    slot,
                    identity: if loaded { "unset" } else { "empty" }.to_owned(),
                    ..Default::default()
                });
                continue;
            };
            let (identity, tray) = tray_of(slot, material, raw);
            self.tray_identity.push(identity);
            self.ams_trays.push(tray);
        }
        // The external spools (254, and 255 on a two-nozzle printer) are reported apart
        // from the AMS units: keep them across AMS-only reports.
        self.ams_trays
            .extend(before_trays.into_iter().filter(|t| is_external(t.slot)));
        self.tray_identity
            .extend(before_ids.into_iter().filter(|i| is_external(i.slot)));
    }

    /// The external spool holder (`vt_tray`, slot 254): replaces the previous one.
    fn merge_vt_tray(&mut self, vt: &Value) {
        self.merge_external(EXTERNAL_SLOT, vt);
    }

    /// `vir_slot` (X2D, H2D): one entry per external spool holder, `id` 255 the main
    /// (right) nozzle's, 254 the left one's (ha-bambulab `models.py`).
    fn merge_vir_slots(&mut self, list: &Value) {
        for v in list.as_array().into_iter().flatten() {
            let slot = id_of(v);
            if is_external(slot) {
                self.external_slots.insert(slot);
                self.merge_external(slot, v);
            }
        }
    }

    /// One external spool holder: replaces what was reported for `slot` before.
    fn merge_external(&mut self, slot: u32, vt: &Value) {
        self.ams_trays.retain(|t| t.slot != slot);
        self.tray_identity.retain(|i| i.slot != slot);
        let Some(raw) = vt.as_object() else {
            return;
        };
        let Some(material) = text(raw, "tray_type") else {
            return;
        };
        let (identity, tray) = tray_of(slot, material, raw);
        self.tray_identity.push(identity);
        self.ams_trays.push(tray);
    }
}

/// Slot number of the external spool holder.
const EXTERNAL_SLOT: u32 = ctl::EXTERNAL_SLOT;

/// An external spool holder's slot (254; 255 is the second on two-nozzle printers).
fn is_external(slot: u32) -> bool {
    slot == 254 || slot == 255
}

/// A numeric `id` field (a string in Bambu reports).
fn id_of(v: &Value) -> u32 {
    v.get("id")
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// A hex bit field such as `tray_exist_bits: "f"`.
fn hex_bits(v: Option<&Value>) -> Option<u64> {
    u64::from_str_radix(v?.as_str()?, 16).ok()
}

/// Bit `n` of a reported bit field; `None` when the printer didn't say.
fn bit(bits: Option<u64>, n: u32) -> Option<bool> {
    bits.filter(|_| n < u64::BITS).map(|b| b & (1u64 << n) != 0)
}

/// A non-empty text field of a tray.
fn text(raw: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    raw.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// A loaded tray with a type set. Only `tray_uuid` marks a Bambu spool the AMS read (a
/// spool carries two tags but one uuid; the AMS reports zeros for "no tag"), and only
/// such a tray has a meaningful `remain` (docs/12).
fn tray_of(
    slot: u32,
    material: String,
    raw: &serde_json::Map<String, Value>,
) -> (TrayIdentity, AmsTray) {
    let uuid = text(raw, "tray_uuid").filter(|s| s.chars().any(|c| c != '0'));
    let remaining = uuid
        .as_ref()
        .and_then(|_| raw.get("remain").and_then(Value::as_u64))
        .map(|r| r.min(100) as u8);
    // Strip alpha if present (RRGGBBAA → RRGGBB).
    let color =
        raw.get("tray_color")
            .and_then(Value::as_str)
            .map(|c| match (c.len(), c.get(..6)) {
                (8, Some(rgb)) => rgb.to_owned(),
                _ => c.to_owned(),
            });
    let identity = TrayIdentity {
        slot,
        identity: if uuid.is_some() { "rfid" } else { "reported" }.to_owned(),
        tray_uuid: uuid,
        tray_info_idx: text(raw, "tray_info_idx"),
        weight_g: text(raw, "tray_weight")
            .and_then(|w| w.parse().ok())
            .filter(|w| *w > 0),
        name: text(raw, "tray_sub_brands"),
    };
    let tray = AmsTray {
        slot,
        color,
        material: Some(material),
        remaining,
    };
    (identity, tray)
}

// ---------------------------------------------------------------------------
// TLS: TOFU cert pinning
// ---------------------------------------------------------------------------

/// Compute SHA-256 fingerprint of a DER-encoded certificate.
pub fn cert_fingerprint(der: &[u8]) -> String {
    let hash = Sha256::digest(der);
    hex::encode(hash)
}

/// A rustls certificate verifier that accepts any cert but captures its
/// SHA-256 fingerprint for TOFU verification after the handshake.
#[derive(Debug)]
struct TofuCertVerifier {
    captured: Arc<std::sync::Mutex<Option<String>>>,
}

impl rumqttc::tokio_rustls::rustls::client::danger::ServerCertVerifier for TofuCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rumqttc::tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rumqttc::tokio_rustls::rustls::pki_types::CertificateDer<'_>],
        _server_name: &rumqttc::tokio_rustls::rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rumqttc::tokio_rustls::rustls::pki_types::UnixTime,
    ) -> Result<
        rumqttc::tokio_rustls::rustls::client::danger::ServerCertVerified,
        rumqttc::tokio_rustls::rustls::Error,
    > {
        let fp = cert_fingerprint(end_entity.as_ref());
        if let Ok(mut guard) = self.captured.lock() {
            *guard = Some(fp);
        }
        Ok(rumqttc::tokio_rustls::rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rumqttc::tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _dss: &rumqttc::tokio_rustls::rustls::DigitallySignedStruct,
    ) -> Result<
        rumqttc::tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
        rumqttc::tokio_rustls::rustls::Error,
    > {
        Ok(rumqttc::tokio_rustls::rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rumqttc::tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _dss: &rumqttc::tokio_rustls::rustls::DigitallySignedStruct,
    ) -> Result<
        rumqttc::tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
        rumqttc::tokio_rustls::rustls::Error,
    > {
        Ok(rumqttc::tokio_rustls::rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rumqttc::tokio_rustls::rustls::SignatureScheme> {
        use rumqttc::tokio_rustls::rustls::SignatureScheme;
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
        ]
    }
}

/// Build a TLS config with TOFU cert capture.
/// Returns (TlsConfiguration, captured_fingerprint_handle).
fn build_tls_config() -> (TlsConfiguration, Arc<std::sync::Mutex<Option<String>>>) {
    use rumqttc::tokio_rustls::rustls::ClientConfig;

    let captured: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));

    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TofuCertVerifier {
            captured: Arc::clone(&captured),
        }))
        .with_no_client_auth();

    (TlsConfiguration::Rustls(Arc::new(config)), captured)
}

// ---------------------------------------------------------------------------
// FTPS helpers (sync FTP in spawn_blocking — suppaftp async uses async-std)
// ---------------------------------------------------------------------------

/// Connect to the printer's implicit FTPS (port 990) using sync suppaftp
/// wrapped in spawn_blocking. Uses native-tls with danger_accept_invalid_certs
/// since Bambu printers use self-signed certs.
pub(crate) fn ftps_connect_sync(
    host: &str,
    access_code: &str,
) -> Result<suppaftp::NativeTlsFtpStream, AppError> {
    use suppaftp::{NativeTlsConnector, NativeTlsFtpStream};

    let connector = NativeTlsConnector::from(
        native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| AppError::Driver(format!("ftps tls: {e}")))?,
    );

    // A path may carry the MQTT port (`host:8883`); FTPS is always on 990.
    let (host, _) = mqtt_host_port(host);
    let addr = format!("{host}:990");
    let mut ftp = NativeTlsFtpStream::connect_secure_implicit(addr, connector, &host)
        .map_err(|e| AppError::Driver(format!("ftps connect: {e}")))?;

    ftp.login("bblp", access_code)
        .map_err(|e| AppError::Driver(format!("ftps login: {e}")))?;

    Ok(ftp)
}

// ---------------------------------------------------------------------------
// LAN probes for setup / discovery (read-only: no MQTT, no commands)
// ---------------------------------------------------------------------------

/// Common names (OID 2.5.4.3) in a DER certificate, in order: issuer first, then subject.
pub fn der_common_names(der: &[u8]) -> Vec<String> {
    const CN_OID: [u8; 5] = [0x06, 0x03, 0x55, 0x04, 0x03];
    let mut out = Vec::new();
    let mut i = 0;
    while i + CN_OID.len() + 2 <= der.len() {
        if der[i..i + CN_OID.len()] == CN_OID {
            let tag = der[i + CN_OID.len()];
            let len = der[i + CN_OID.len() + 1] as usize;
            let start = i + CN_OID.len() + 2;
            if matches!(tag, 0x0C | 0x13 | 0x14 | 0x16) && len < 0x80 && start + len <= der.len() {
                out.push(String::from_utf8_lossy(&der[start..start + len]).into_owned());
                i = start + len;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// What the printer's MQTT TLS certificate says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsIdentity {
    pub issuer_cn: Option<String>,
    pub subject_cn: Option<String>,
}

impl TlsIdentity {
    /// Bambu printers present a certificate issued by "BBL CA" (or a BBL device CA)
    /// whose subject CN is the serial number.
    pub fn bambu_serial(&self) -> Option<&str> {
        let issuer = self.issuer_cn.as_deref()?;
        if !issuer.contains("BBL") {
            return None;
        }
        self.subject_cn.as_deref().filter(|s| {
            !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric())
        })
    }
}

/// TLS handshake with port 8883 to read the certificate (no MQTT session is opened).
pub async fn probe_tls_identity(host: &str, timeout: Duration) -> Result<TlsIdentity, AppError> {
    let host = host.to_owned();
    let run = tokio::task::spawn_blocking(move || -> Result<TlsIdentity, AppError> {
        use std::net::{TcpStream, ToSocketAddrs};
        let addr = (host.as_str(), 8883u16)
            .to_socket_addrs()
            .map_err(|e| AppError::Driver(format!("resolve {host}: {e}")))?
            .next()
            .ok_or_else(|| AppError::Driver(format!("no address for {host}")))?;
        let tcp = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| AppError::Driver(format!("port 8883: {e}")))?;
        tcp.set_read_timeout(Some(timeout)).ok();
        tcp.set_write_timeout(Some(timeout)).ok();
        let connector = native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(|e| AppError::Driver(format!("tls: {e}")))?;
        let stream = connector
            .connect(&host, tcp)
            .map_err(|e| AppError::Driver(format!("tls handshake: {e}")))?;
        let der = stream
            .peer_certificate()
            .map_err(|e| AppError::Driver(format!("tls cert: {e}")))?
            .ok_or_else(|| AppError::Driver("no certificate".into()))?
            .to_der()
            .map_err(|e| AppError::Driver(format!("tls cert: {e}")))?;
        let cns = der_common_names(&der);
        Ok(TlsIdentity {
            issuer_cn: cns.first().cloned(),
            subject_cn: cns.get(1).cloned(),
        })
    });
    match tokio::time::timeout(timeout * 2, run).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(AppError::Driver(format!("tls probe task: {e}"))),
        Err(_) => Err(AppError::Driver("timed out".into())),
    }
}

/// Sign in to the printer's FTPS (port 990) with `bblp` + access code, then sign out.
/// Proves the access code without opening MQTT or sending any command.
pub async fn check_access_code(
    host: &str,
    access_code: &str,
    timeout: Duration,
) -> Result<(), AppError> {
    let host = host.to_owned();
    let code = access_code.to_owned();
    let run = tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        let mut ftp = ftps_connect_sync(&host, &code)?;
        let _ = ftp.quit();
        Ok(())
    });
    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(AppError::Driver(format!("access code check task: {e}"))),
        Err(_) => Err(AppError::Driver("timed out".into())),
    }
}

// ---------------------------------------------------------------------------
// BambuDriver
// ---------------------------------------------------------------------------

/// A Bambu Lab LAN MQTT printer driver.
pub struct BambuDriver {
    config: BambuConfig,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    status: Arc<RwLock<CachedStatus>>,
    capabilities: Arc<RwLock<Option<PrinterCapabilities>>>,
    shutdown_tx: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Commands for the connection loop to publish on `device/<serial>/request`.
    cmd_tx: mpsc::UnboundedSender<Outbound>,
    cmd_rx: Arc<Mutex<mpsc::UnboundedReceiver<Outbound>>>,
    /// The MQTT session is up (commands fail fast when it is not).
    online: Arc<AtomicBool>,
    /// Published requests waiting for their reply, and the next `sequence_id`.
    pending: Pending,
    seq: AtomicU64,
    /// The firmware version: the stored one until `get_version` answers.
    firmware: Arc<RwLock<Option<String>>>,
}

impl BambuDriver {
    pub fn new(config: BambuConfig, bus_tx: Arc<broadcast::Sender<ServerEvent>>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let mut status = CachedStatus::default();
        status.set_serial(&config.serial);
        Self {
            firmware: Arc::new(RwLock::new(config.firmware.clone())),
            config,
            bus_tx,
            status: Arc::new(RwLock::new(status)),
            capabilities: Arc::new(RwLock::new(None)),
            shutdown_tx,
            task: Mutex::new(None),
            cmd_tx,
            cmd_rx: Arc::new(Mutex::new(cmd_rx)),
            online: Arc::new(AtomicBool::new(false)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            // Seeded from the clock (seconds, fits the printer's 32-bit field), so a
            // fresh run never repeats an id the printer has already seen.
            seq: AtomicU64::new(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(1),
            ),
        }
    }

    /// Publish one payload through the connection loop and wait until it went out,
    /// then for the printer's echo (`result`/`reason`, same `sequence_id`). A refusal
    /// is an error with the printer's reason. No echo in time is logged, not an error:
    /// whether every firmware answers every command is not proven.
    async fn publish(&self, payload: Value, qos1: bool) -> Result<(), AppError> {
        self.publish_replied(payload, qos1).await.map(|_| ())
    }

    /// [`Self::publish`], telling whether the printer answered (`true`) or stayed silent.
    async fn publish_replied(&self, mut payload: Value, qos1: bool) -> Result<bool, AppError> {
        if !self.online.load(Ordering::SeqCst) {
            return Err(AppError::Driver("the printer is offline".into()));
        }
        let printer_id = self.config.printer_id;
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let id = ctl::stamp_sequence(&mut payload, seq);
        let command = payload
            .as_object()
            .and_then(|o| o.values().find_map(|v| v.get("command")))
            .and_then(|c| c.as_str())
            .unwrap_or("?")
            .to_string();
        let reply_rx = match &id {
            Some(id) => {
                let (tx, rx) = oneshot::channel();
                self.pending.lock().await.insert(id.clone(), tx);
                Some(rx)
            }
            None => None,
        };
        info!(printer_id, %command, sequence_id = ?id, "bambu: request published");
        let (done, rx) = oneshot::channel();
        let sent = self
            .cmd_tx
            .send(Outbound {
                payload,
                qos1,
                done,
            })
            .map_err(|_| AppError::Driver("the connection loop has stopped".into()));
        let went = match sent {
            Ok(()) => match tokio::time::timeout(Duration::from_secs(10), rx).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err(AppError::Driver("the connection dropped".into())),
                Err(_) => Err(AppError::Driver(
                    "the printer did not take the command".into(),
                )),
            },
            Err(e) => Err(e),
        };
        if let Err(e) = went {
            if let Some(id) = &id {
                self.pending.lock().await.remove(id);
            }
            return Err(e);
        }
        let (Some(id), Some(rx)) = (id, reply_rx) else {
            return Ok(false);
        };
        match tokio::time::timeout(REPLY_TIMEOUT, rx).await {
            Ok(Ok(reply)) => match reply.refusal() {
                Some(why) => Err(AppError::Driver(why)),
                None => Ok(true),
            },
            _ => {
                self.pending.lock().await.remove(&id);
                warn!(printer_id, %command, sequence_id = %id, "bambu: no reply from the printer");
                Ok(false)
            }
        }
    }

    /// Control only when proven (docs/12), checked again here so no caller can skip it.
    async fn ensure_control(&self) -> Result<(), AppError> {
        let fw = self.firmware.read().await.clone();
        ctl::lan_control(
            Some(&self.config.serial),
            fw.as_deref(),
            self.config.developer_mode,
        )
        .map(|_| ())
        .map_err(|why| AppError::InvalidInput(why.into()))
    }

    fn spawn_loop(&self) -> tokio::task::JoinHandle<()> {
        let printer_id = self.config.printer_id;
        let host = self.config.host.clone();
        let serial = self.config.serial.clone();
        let access_code = self.config.access_code.clone();
        let tls_fingerprint = self.config.tls_fingerprint.clone();
        let pool = self.config.pool.clone();
        let bus_tx = Arc::clone(&self.bus_tx);
        let status = Arc::clone(&self.status);
        let capabilities = Arc::clone(&self.capabilities);
        let cmd_rx = Arc::clone(&self.cmd_rx);
        let online = Arc::clone(&self.online);
        let firmware = Arc::clone(&self.firmware);
        let pending = Arc::clone(&self.pending);
        let mut shutdown_rx = self.shutdown_tx.subscribe();

        tokio::spawn(async move {
            let mut backoff = Duration::from_secs(2);
            let max_backoff = Duration::from_secs(60);

            loop {
                if *shutdown_rx.borrow() {
                    break;
                }

                info!(printer_id, host = %host, "bambu: connecting");

                match Self::run_connection(
                    printer_id,
                    &host,
                    &serial,
                    &access_code,
                    &tls_fingerprint,
                    &pool,
                    &bus_tx,
                    &status,
                    &capabilities,
                    &cmd_rx,
                    &online,
                    &firmware,
                    &pending,
                    &mut shutdown_rx,
                )
                .await
                {
                    Ok(()) => {
                        online.store(false, Ordering::SeqCst);
                        info!(printer_id, "bambu: disconnected cleanly");
                        break;
                    }
                    Err(e) => {
                        online.store(false, Ordering::SeqCst);
                        warn!(printer_id, "bambu: connection lost: {e}");
                        let _ = bus_tx.send(ServerEvent::PrinterConnection {
                            printer_id,
                            event: ConnectionEvent {
                                kind: ConnectionEventKind::Offline,
                                active_path: None,
                            },
                        });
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

                if *shutdown_rx.borrow() {
                    break;
                }

                info!(
                    printer_id,
                    backoff_secs = backoff.as_secs(),
                    "bambu: reconnecting after backoff"
                );
                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {},
                    _ = shutdown_rx.changed() => { break; }
                }
                backoff = (backoff * 2).min(max_backoff);
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_connection(
        printer_id: i64,
        host: &str,
        serial: &str,
        access_code: &str,
        tls_fingerprint: &Option<String>,
        pool: &SqlitePool,
        bus_tx: &broadcast::Sender<ServerEvent>,
        status: &RwLock<CachedStatus>,
        capabilities: &RwLock<Option<PrinterCapabilities>>,
        cmd_rx: &Mutex<mpsc::UnboundedReceiver<Outbound>>,
        online: &AtomicBool,
        firmware: &RwLock<Option<String>>,
        pending: &Pending,
        shutdown_rx: &mut watch::Receiver<bool>,
    ) -> Result<(), AppError> {
        let report_topic = format!("device/{serial}/report");
        let request_topic = format!("device/{serial}/request");

        // Build MQTT options with TOFU cert capture.
        let client_id = format!("foreman-{printer_id}-{}", uuid::Uuid::new_v4().simple());
        let (mqtt_host, mqtt_port) = mqtt_host_port(host);
        let mut opts = MqttOptions::new(&client_id, mqtt_host, mqtt_port);
        opts.set_credentials("bblp", access_code);
        opts.set_keep_alive(Duration::from_secs(30));
        // A full report from newer printers (X2D: ~14 kB) is above rumqttc's 10 kB
        // default; a larger packet drops the connection.
        opts.set_max_packet_size(MAX_PACKET, MAX_PACKET);

        let (tls_config, captured_fp) = build_tls_config();
        opts.set_transport(Transport::tls_with_config(tls_config));

        let (client, mut eventloop) = AsyncClient::new(opts, 64);
        eventloop.set_network_options(network_options());

        // Subscribe to report topic.
        client
            .subscribe(&report_topic, QoS::AtMostOnce)
            .await
            .map_err(|e| AppError::Driver(format!("mqtt subscribe: {e}")))?;

        // Drive the event loop briefly to complete the TLS handshake + CONNACK.
        // We need to poll until we see the SubAck (which means TLS + MQTT are done).
        let handshake_deadline = Instant::now() + CONNECT_TIMEOUT;
        let mut connected = false;
        while Instant::now() < handshake_deadline {
            tokio::select! {
                event = eventloop.poll() => {
                    let event = event
                        .map_err(|e| AppError::Driver(format!("mqtt handshake: {e}")))?;
                    if let Event::Incoming(Packet::SubAck(_)) = event {
                        connected = true;
                        break;
                    }
                }
                _ = shutdown_rx.changed() => {
                    let _ = client.disconnect().await;
                    return Ok(());
                }
            }
        }
        if !connected {
            return Err(AppError::Driver(
                "mqtt handshake timeout: no SubAck received".into(),
            ));
        }

        // --- TOFU fingerprint check ---
        let observed_fp = captured_fp
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| {
                AppError::Driver("TLS cert fingerprint not captured during handshake".into())
            })?;

        match tls_fingerprint {
            Some(stored) if stored != &observed_fp => {
                // Mismatch — refuse connection.
                error!(
                    printer_id,
                    stored = %stored,
                    observed = %observed_fp,
                    "bambu: TLS certificate changed! Refusing connection."
                );
                let _ = bus_tx.send(ServerEvent::PrinterConnection {
                    printer_id,
                    event: ConnectionEvent {
                        kind: ConnectionEventKind::Offline,
                        active_path: Some("certificate changed".to_owned()),
                    },
                });
                let _ = client.disconnect().await;
                return Err(AppError::Driver(
                    "TLS certificate fingerprint mismatch — certificate changed. \
                     Clear the pin via 'Trust new certificate' to reconnect."
                        .into(),
                ));
            }
            Some(_stored) => {
                info!(printer_id, "bambu: TLS cert fingerprint matches stored pin");
            }
            None => {
                // First connect — store the fingerprint (TOFU).
                info!(
                    printer_id,
                    fingerprint = %observed_fp,
                    "bambu: TOFU — pinning TLS cert fingerprint"
                );
                if let Err(e) =
                    crate::repo::printer::update_tls_fingerprint(pool, printer_id, &observed_fp)
                        .await
                {
                    warn!(printer_id, "bambu: failed to store TLS fingerprint: {e}");
                }
            }
        }

        // Publish online event.
        let _ = bus_tx.send(ServerEvent::PrinterConnection {
            printer_id,
            event: ConnectionEvent {
                kind: ConnectionEventKind::Online,
                active_path: None,
            },
        });

        // Send pushall to get the full state dump, and get_version for the firmware
        // (control is allowed by proof: docs/12). Both are read-only requests.
        for payload in [ctl::pushall(), ctl::get_version()] {
            client
                .publish(
                    &request_topic,
                    QoS::AtMostOnce,
                    false,
                    serde_json::to_vec(&payload).unwrap_or_default(),
                )
                .await
                .map_err(|e| AppError::Driver(format!("mqtt request: {e}")))?;
        }
        online.store(true, Ordering::SeqCst);

        // Init capabilities from serial.
        caps_from_serial(
            serial,
            capabilities
                .write()
                .await
                .get_or_insert_with(PrinterCapabilities::default),
        );

        // Throttle: max 2 status events per second.
        let min_interval = Duration::from_millis(500);
        let mut last_publish = Instant::now() - min_interval;
        let mut camera_logged = false;
        let mut state_logged = false;
        // Reports that came before one named the printer's state (not published).
        let mut held_back = 0u32;

        // Event loop.
        loop {
            tokio::select! {
                event = eventloop.poll() => {
                    let event = event
                        .map_err(|e| AppError::Driver(format!("mqtt poll: {e}")))?;

                    if let Event::Incoming(Packet::Publish(publish)) = event {
                        if publish.topic == report_topic {
                            let payload: Value = match serde_json::from_slice(&publish.payload) {
                                Ok(v) => v,
                                Err(e) => {
                                    debug!(printer_id, "bambu: bad JSON: {e}");
                                    continue;
                                }
                            };

                            // The echo of a request: logged, and handed to the waiting
                            // publish (matched by sequence_id).
                            if let Some(reply) = ctl::parse_reply(&payload) {
                                info!(
                                    printer_id,
                                    kind = %reply.kind,
                                    command = %reply.command,
                                    sequence_id = %reply.sequence_id,
                                    result = %reply.result,
                                    reason = %reply.reason,
                                    "bambu: reply"
                                );
                                if let Some(tx) = pending.lock().await.remove(&reply.sequence_id) {
                                    let _ = tx.send(reply);
                                }
                            }

                            // `get_version` answer: the firmware, kept for the proof.
                            if let Some(v) = payload
                                .get("info")
                                .filter(|i| i.get("command").and_then(|c| c.as_str()) == Some("get_version"))
                                .and_then(ctl::firmware_from_version_report)
                            {
                                info!(printer_id, firmware = %v, "bambu: firmware version");
                                *firmware.write().await = Some(v.clone());
                                capabilities
                                    .write()
                                    .await
                                    .get_or_insert_with(PrinterCapabilities::default)
                                    .firmware_version = Some(v.clone());
                                if let Err(e) = crate::repo::printer::set_bambu_firmware(pool, printer_id, &v).await {
                                    warn!(printer_id, "bambu: could not store firmware version: {e}");
                                }
                            }

                            if let Some(print) = payload.get("print") {
                                let mut s = status.write().await;
                                s.merge_report(print);

                                // Log camera info once.
                                if !camera_logged {
                                    if let Some(has_cam) = s.has_camera {
                                        info!(
                                            printer_id,
                                            has_camera = has_cam,
                                            has_xcam = s.has_xcam,
                                            resolution = ?s.camera_resolution,
                                            "bambu: camera info from report"
                                        );
                                        camera_logged = true;
                                    }
                                }

                                // Until a report names the state, "idle" is only the
                                // default: said mid-print it would end the open job.
                                let state_known = s.state_known;
                                if !state_known {
                                    held_back += 1;
                                } else if !state_logged {
                                    state_logged = true;
                                    info!(
                                        printer_id,
                                        gcode_state = s.gcode_state.as_deref().unwrap_or("-"),
                                        held_back,
                                        "bambu: first state on this connection"
                                    );
                                }
                                drop(s);

                                // Throttled status publish.
                                let now = Instant::now();
                                if state_known && now.duration_since(last_publish) >= min_interval {
                                    last_publish = now;

                                    let s = status.read().await;
                                    let ps = s.to_printer_status();

                                    // Update capabilities from dynamic status fields.
                                    let mut caps_guard = capabilities.write().await;
                                    let caps = caps_guard.get_or_insert_with(PrinterCapabilities::default);
                                    s.update_caps(caps);
                                    // The chamber camera is proxied by Foreman (JPEG on TCP 6000):
                                    // the paths below answer from the printer's own address.
                                    // X1 / X2D / H2D: H.264 over RTSPS, decoded by the browser.
                                    let video = s.rtsp;
                                    if s.has_camera == Some(true)
                                        && (caps.webcams.is_empty()
                                            || caps.webcams[0].snapshot_url.is_some() == video)
                                    {
                                        caps.webcams = vec![crate::driver::WebcamInfo {
                                            name: "Chamber camera".into(),
                                            stream_url: Some(if video {
                                                format!("/api/printers/{printer_id}/video")
                                            } else {
                                                format!("/api/printers/{printer_id}/stream")
                                            }),
                                            snapshot_url: (!video).then(|| {
                                                format!("/api/printers/{printer_id}/snapshot")
                                            }),
                                        }];
                                    }
                                    drop(caps_guard);

                                    let _ = bus_tx.send(ServerEvent::PrinterStatus {
                                        printer_id,
                                        status: ps,
                                    });
                                }
                            }
                        }
                    }
                }

                // A command from send_command / start_print_with.
                out = async { cmd_rx.lock().await.recv().await } => {
                    if let Some(o) = out {
                        let qos = if o.qos1 { QoS::AtLeastOnce } else { QoS::AtMostOnce };
                        let sent = client
                            .publish(&request_topic, qos, false, serde_json::to_vec(&o.payload).unwrap_or_default())
                            .await
                            .map_err(|e| AppError::Driver(format!("mqtt publish: {e}")));
                        let _ = o.done.send(sent);
                    }
                }

                _ = shutdown_rx.changed() => {
                    info!(printer_id, "bambu: shutdown signal");
                    let _ = client.disconnect().await;
                    return Ok(());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// PrinterDriver impl
// ---------------------------------------------------------------------------

#[async_trait]
impl PrinterDriver for BambuDriver {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        let handle = self.spawn_loop();
        let mut task = self.task.lock().await;
        *task = Some(handle);

        // Wait briefly for initial pushall response.
        tokio::time::sleep(Duration::from_secs(3)).await;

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
        self.ensure_control().await?;
        let node = self
            .status
            .read()
            .await
            .light_node
            .clone()
            .unwrap_or_else(|| "chamber_light".to_owned());
        // Validate everything first, then send: a bad value never half-applies.
        let payloads = ctl::payloads_for(&cmd, &node)?;
        for (payload, qos1) in payloads {
            self.publish(payload, qos1).await?;
        }
        // The A1 and P1 send `lights_report` only in a full report, not in the
        // updates after a switch: show the state the printer accepted.
        if let PrinterCommand::SetLight {
            brightness,
            node: light,
            ..
        } = &cmd
        {
            let ps = {
                let mut s = self.status.write().await;
                let mode = if *brightness > 0.0 { "on" } else { "off" };
                s.lights
                    .insert(light.clone().unwrap_or(node), mode.to_owned());
                s.to_printer_status()
            };
            let _ = self.bus_tx.send(ServerEvent::PrinterStatus {
                printer_id: self.config.printer_id,
                status: ps,
            });
        }
        Ok(())
    }

    async fn set_ams_filament(&self, setting: AmsSlotSetting) -> Result<(), AppError> {
        self.ensure_control().await?;
        self.publish(ctl::ams_filament_setting(&setting)?, false)
            .await
    }

    fn storage(&self) -> Option<Arc<dyn crate::storage::PrinterStorage>> {
        Some(Arc::new(crate::drivers::bambu_files::BambuStorage::new(
            self.config.host.clone(),
            self.config.access_code.clone(),
        )))
    }

    async fn list_files(&self, path: Option<&str>) -> Result<Vec<PrinterFile>, AppError> {
        let host = self.config.host.clone();
        let access_code = self.config.access_code.clone();
        let dir = path.unwrap_or("/").to_owned();

        tokio::task::spawn_blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &access_code)?;

            let entries = ftp
                .nlst(Some(&dir))
                .map_err(|e| AppError::Driver(format!("ftps list: {e}")))?;

            let mut files = Vec::new();
            for entry in entries {
                let name = entry.trim().to_owned();
                if name.is_empty() || name == "." || name == ".." {
                    continue;
                }
                let full_path = if dir == "/" {
                    format!("/{name}")
                } else {
                    format!("{dir}/{name}")
                };
                let size = ftp.size(&full_path).ok().map(|s| s as u64);
                files.push(PrinterFile {
                    path: full_path,
                    size,
                    modified: None,
                });
            }

            let _ = ftp.quit();
            Ok(files)
        })
        .await
        .map_err(|e| AppError::Driver(format!("ftps task join: {e}")))?
    }

    async fn upload_file(&self, path: &str, data: Vec<u8>) -> Result<(), AppError> {
        let host = self.config.host.clone();
        let access_code = self.config.access_code.clone();
        // Writes stay inside /foreman/ on the SD card.
        let path = format!("/{}", crate::drivers::bambu_files::foreman_path(path)?);

        tokio::task::spawn_blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &access_code)?;

            let mut cursor = std::io::Cursor::new(data);
            ftp.put_file(&path, &mut cursor)
                .map_err(|e| AppError::Driver(format!("ftps upload: {e}")))?;

            let _ = ftp.quit();
            Ok(())
        })
        .await
        .map_err(|e| AppError::Driver(format!("ftps task join: {e}")))?
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        let host = self.config.host.clone();
        let access_code = self.config.access_code.clone();
        // Deletes stay inside /foreman/ on the SD card.
        let path = format!("/{}", crate::drivers::bambu_files::foreman_path(path)?);

        tokio::task::spawn_blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &access_code)?;

            ftp.rm(&path)
                .map_err(|e| AppError::Driver(format!("ftps delete: {e}")))?;

            let _ = ftp.quit();
            Ok(())
        })
        .await
        .map_err(|e| AppError::Driver(format!("ftps task join: {e}")))?
    }

    async fn start_print(&self, path: &str) -> Result<(), AppError> {
        self.start_print_with(path, &StartOptions::default()).await
    }

    /// `print.project_file` for a plate Foreman uploaded to `/foreman/` (mqtt.md
    /// "print.project_file"). The filament slots come from Send's match.
    async fn start_print_with(&self, path: &str, opts: &StartOptions) -> Result<(), AppError> {
        self.ensure_control().await?;
        let rel = crate::drivers::bambu_files::foreman_path(path)?;
        {
            let st = self.status.read().await;
            if let Some(why) = ctl::start_blocker(st.gcode_state.as_deref(), st.hms_codes.len()) {
                return Err(AppError::Driver(format!("start refused: {why}")));
            }
        }
        // ha-bambulab: `subtask_name = os.path.basename(filepath)`, extension included.
        let name = rel.rsplit('/').next().unwrap_or(&rel);
        // Every `project_file` carries the file's real MD5 (the cloud's own echo does).
        let md5 = opts.md5.as_deref().ok_or_else(|| {
            AppError::InvalidInput("a Bambu start needs the file's md5 (internal)".into())
        })?;
        // The file is already on the SD card: `file:///sdcard/foreman/<name>`.
        let payload = ctl::project_file(
            &format!("file:///sdcard/{rel}"),
            name,
            md5,
            opts,
            &ctl::build_mapping(&opts.slots),
        );
        let replied = self.publish_replied(payload, true).await?;
        if !replied {
            // No echo to trust: the printer has to show the job by leaving IDLE.
            if !wait_job_started(&self.status, JOB_START_TIMEOUT, Duration::from_millis(500)).await
            {
                return Err(AppError::Driver("printer didn't start the job".into()));
            }
        }
        Ok(())
    }

    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(self.status.read().await.to_printer_status())
    }
}

#[cfg(test)]
mod end_state_tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_start_with_no_echo_needs_the_printer_to_leave_idle() {
        use std::sync::Arc;
        let st = Arc::new(RwLock::new(CachedStatus::default()));
        st.write()
            .await
            .merge_report(&json!({"gcode_state": "IDLE"}));
        let none =
            wait_job_started(&st, Duration::from_millis(120), Duration::from_millis(10)).await;
        assert!(!none, "still IDLE: the job did not start");
        let st2 = st.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            st2.write()
                .await
                .merge_report(&json!({"gcode_state": "PREPARE"}));
        });
        assert!(wait_job_started(&st, Duration::from_millis(500), Duration::from_millis(10)).await);
    }

    /// A delta without `gcode_state` (what a P1/A1 sends between full reports) says
    /// nothing about the state: the run loop publishes only once it is known.
    #[test]
    fn home_flag_says_which_axes_are_homed_and_zero_says_nothing() {
        let mut c = CachedStatus::default();
        c.merge_report(&json!({"gcode_state": "IDLE"}));
        assert_eq!(c.to_printer_status().motion, None);
        // The A1's own report: other flags set, no axis homed.
        c.merge_report(&json!({"home_flag": 846022040}));
        let m = c.to_printer_status().motion.expect("motion");
        assert_eq!(m.homed, Some([false; 3]));
        assert_eq!(m.position, [None; 3]);
        c.merge_report(&json!({"home_flag": 0b011}));
        let m = c.to_printer_status().motion.expect("motion");
        assert_eq!(m.homed, Some([true, true, false]));
        c.merge_report(&json!({"home_flag": 0}));
        assert_eq!(c.to_printer_status().motion, None);
    }

    #[test]
    fn x2d_device_block_gives_both_nozzles_chamber_and_bed() {
        let mut c = CachedStatus::default();
        c.set_serial("20P00000000000");
        // Shape of the owner's X2D report (2026-12-17), with heaters set: packed
        // temps are target << 16 | now. `extruder.state` 0x12: 2 nozzles, left active.
        c.merge_report(&json!({
            "nozzle_temper": 999.0, "nozzle_target_temper": 999.0,
            "device": {
                "bed": {"info": {"temp": (60 << 16) | 41}},
                "ctc": {"info": {"temp": (45 << 16) | 33}},
                "extruder": {"state": 0x12, "info": [
                    {"id": 0, "temp": 28},
                    {"id": 1, "temp": (220 << 16) | 180}
                ]},
                "nozzle": {"info": [
                    {"id": 0, "diameter": 0.4, "type": "HS01"},
                    {"id": 1, "diameter": 0.6, "type": "HH01"}
                ]}
            }
        }));
        let s = c.to_printer_status();
        assert_eq!(
            s.nozzle,
            Some(TempReading {
                actual: 180.0,
                target: 220.0
            })
        );
        assert_eq!(
            s.bed,
            Some(TempReading {
                actual: 41.0,
                target: 60.0
            })
        );
        let m = s.machine.expect("machine readings");
        assert_eq!(
            m.chamber,
            Some(TempReading {
                actual: 33.0,
                target: 45.0
            })
        );
        assert_eq!(m.nozzles.len(), 2);
        assert_eq!(
            (m.nozzles[0].label.as_str(), m.nozzles[0].active),
            ("Right", false)
        );
        assert_eq!(m.nozzles[0].actual, 28.0);
        assert_eq!(m.nozzles[0].kind.as_deref(), Some("HS01"));
        assert_eq!(
            (m.nozzles[1].label.as_str(), m.nozzles[1].active),
            ("Left", true)
        );
        assert_eq!(m.nozzles[1].diameter, Some(0.6));
        assert_eq!(model_from_serial("20P00000000000"), Some("X2D"));
    }

    #[test]
    fn x2d_vir_slot_gives_two_external_spools() {
        let mut c = CachedStatus::default();
        let empty = |id: &str| json!({"id": id, "tray_type": "", "tray_color": "00000000"});
        c.merge_report(&json!({"vir_slot": [empty("254"), empty("255")]}));
        let s = c.to_printer_status();
        assert_eq!(s.machine.expect("machine").external_slots, vec![254, 255]);
        assert!(s.ams_trays.is_empty());
        // The right holder gets PETG; an AMS-only delta keeps it.
        c.merge_report(&json!({"vir_slot": [empty("254"),
            {"id": "255", "tray_type": "PETG", "tray_color": "112233FF"}]}));
        c.merge_report(&json!({"ams": {"ams": []}}));
        let trays = c.to_printer_status().ams_trays;
        assert_eq!(trays.len(), 1);
        assert_eq!(
            (trays[0].slot, trays[0].material.as_deref()),
            (255, Some("PETG"))
        );
        assert_eq!(trays[0].color.as_deref(), Some("112233"));
    }

    #[test]
    fn chamber_temper_counts_on_an_x1_only_and_ams_climate_merges() {
        let mut p1s = CachedStatus::default();
        p1s.set_serial("01P00000000000");
        p1s.merge_report(&json!({"chamber_temper": 5.0}));
        assert_eq!(p1s.to_printer_status().machine, None);

        let mut x1 = CachedStatus::default();
        x1.set_serial("00M00000000000");
        x1.merge_report(&json!({"chamber_temper": 31.0, "ams": {"ams": [
            {"id": "0", "humidity": "4", "humidity_raw": "23", "temp": "26.5", "dry_time": 0, "tray": []}
        ]}}));
        // A delta without climate keeps it.
        x1.merge_report(&json!({"ams": {"ams": [{"id": "0", "tray": []}]}}));
        let m = x1.to_printer_status().machine.expect("machine readings");
        assert_eq!(
            m.chamber,
            Some(TempReading {
                actual: 31.0,
                target: 0.0
            })
        );
        assert!(m.nozzles.is_empty());
        assert_eq!(
            m.ams_units,
            vec![AmsUnitReading {
                unit: 0,
                humidity: Some(23),
                humidity_level: Some(4),
                temp: Some(26.5),
                drying_minutes_left: Some(0),
            }]
        );
    }

    #[test]
    fn a_delta_before_the_first_full_report_leaves_the_state_unknown() {
        let mut c = CachedStatus::default();
        c.merge_report(&json!({"nozzle_temper": 219.9, "mc_percent": 40}));
        assert!(!c.state_known, "\"idle\" is only the default here");
        c.merge_report(&json!({"gcode_state": "RUNNING"}));
        assert!(c.state_known);
        assert_eq!(c.to_printer_status().state, PrinterState::Printing);
    }

    #[test]
    fn a_start_is_blocked_from_the_reported_state() {
        let blocked =
            |c: &CachedStatus| ctl::start_blocker(c.gcode_state.as_deref(), c.hms_codes.len());
        let mut c = CachedStatus::default();
        assert!(blocked(&c).is_some(), "no report yet");
        c.merge_report(&json!({"gcode_state": "IDLE"}));
        assert_eq!(blocked(&c), None);
        c.merge_report(&json!({"gcode_state": "PREPARE"}));
        assert!(blocked(&c).is_some(), "a printer that is preparing is busy");
        c.merge_report(&json!({"gcode_state": "RUNNING"}));
        assert!(blocked(&c).is_some());
        c.merge_report(&json!({"gcode_state": "FINISH", "hms": [{"attr": 1, "code": 2}]}));
        assert!(blocked(&c).is_some(), "HMS pending");
        c.merge_report(&json!({"hms": []}));
        assert_eq!(blocked(&c), None);
    }

    #[test]
    fn finish_failed_and_cancel_are_told_apart() {
        let mut c = CachedStatus::default();
        c.merge_report(&json!({"gcode_state": "RUNNING", "print_error": 0}));
        assert_eq!(c.state, PrinterState::Printing);
        assert_eq!(c.print_end, None);
        c.merge_report(&json!({"gcode_state": "FINISH"}));
        assert_eq!(
            (c.state.clone(), c.print_end),
            (PrinterState::Idle, Some(PrintEnd::Complete))
        );

        // User cancel: FAILED + print_error 0x0300400C, no HMS → idle, cancelled.
        c.merge_report(&json!({"gcode_state": "RUNNING", "print_error": 0}));
        c.merge_report(&json!({"gcode_state": "FAILED", "print_error": 50348044u64}));
        assert_eq!(
            (c.state.clone(), c.print_end),
            (PrinterState::Idle, Some(PrintEnd::Cancelled))
        );
        // The cancel code is not shown as an error text.
        assert_eq!(c.to_printer_status().print_message, None);

        // Cancel code arriving after the FAILED state still counts as a cancel.
        c.merge_report(&json!({"gcode_state": "RUNNING", "print_error": 0}));
        c.merge_report(&json!({"gcode_state": "FAILED"}));
        assert_eq!(c.print_end, Some(PrintEnd::Error));
        c.merge_report(&json!({"print_error": 50348044u64}));
        assert_eq!(c.print_end, Some(PrintEnd::Cancelled));

        // Any other failure is an error with the code as the message.
        c.merge_report(&json!({"gcode_state": "RUNNING", "print_error": 0}));
        c.merge_report(&json!({"gcode_state": "FAILED", "print_error": 117473795u64}));
        let st = c.to_printer_status();
        assert_eq!(st.print_end, Some(PrintEnd::Error));
        assert_eq!(st.print_message.as_deref(), Some("print_error 0x07008203"));
    }
}

#[cfg(test)]
mod ams_report_tests {
    use super::*;
    use serde_json::json;

    fn report(c: &mut CachedStatus, ams: Value) {
        c.merge_report(&json!({ "ams": ams }));
    }

    fn pla(id: &str, color: &str) -> Value {
        json!({"id": id, "tray_type": "PLA", "tray_color": color, "tray_info_idx": "GFL99",
               "tray_uuid": "00000000000000000000000000000000", "tray_weight": "0",
               "tag_uid": "A1B2C3D400000100", "remain": 100, "tray_sub_brands": ""})
    }

    fn unit(trays: Vec<Value>) -> Value {
        json!([{"id": "0", "tray": trays}])
    }

    fn kinds(c: &CachedStatus) -> Vec<(u32, String)> {
        c.tray_identity
            .iter()
            .map(|i| (i.slot, i.identity.clone()))
            .collect()
    }

    fn full() -> CachedStatus {
        let mut c = CachedStatus::default();
        report(
            &mut c,
            json!({"tray_exist_bits": "3", "tray_reading_bits": "0", "ams_exist_bits": "1",
                   "ams": unit(vec![pla("0", "FFFFFFFF"), pla("1", "000000FF"),
                                    json!({"id": "2"}), json!({"id": "3"})])}),
        );
        c
    }

    #[test]
    fn a_full_report_lists_every_slot() {
        let c = full();
        assert_eq!(
            kinds(&c),
            [(0, "reported"), (1, "reported"), (2, "empty"), (3, "empty")]
                .map(|(s, k)| (s, k.to_owned()))
        );
        assert_eq!(c.ams_trays.len(), 2);
        // A third-party tray: no uuid (the tag id doesn't count), no percentage, no weight.
        let i = &c.tray_identity[0];
        assert_eq!((&i.tray_uuid, i.weight_g, &i.name), (&None, None, &None));
        assert_eq!(c.ams_trays[0].remaining, None);
        assert_eq!(c.ams_count, 1);
    }

    #[test]
    fn a_delta_leaves_what_it_does_not_mention() {
        let mut c = full();
        report(&mut c, json!({"tray_now": "0"}));
        report(
            &mut c,
            json!({"ams": unit(vec![json!({"id": "1", "tray_color": "FF0000FF"})])}),
        );
        assert_eq!(c.ams_trays.len(), 2);
        assert_eq!(c.ams_trays[0].color.as_deref(), Some("FFFFFF"));
        assert_eq!(c.ams_trays[1].color.as_deref(), Some("FF0000"));
        assert_eq!(c.ams_trays[1].material.as_deref(), Some("PLA"));
    }

    #[test]
    fn insert_remove_and_loaded_but_unset() {
        let mut c = full();
        // Removed: the exist bit goes, whatever fields are still around.
        report(&mut c, json!({"tray_exist_bits": "2"}));
        assert_eq!(kinds(&c)[0], (0, "empty".to_owned()));
        assert_eq!(c.ams_trays.len(), 1);
        // Back, before any type is set: nothing of the old spool comes with it.
        report(
            &mut c,
            json!({"tray_exist_bits": "3", "ams": unit(vec![json!({"id": "0"})])}),
        );
        assert_eq!(kinds(&c)[0], (0, "unset".to_owned()));
        report(&mut c, json!({"ams": unit(vec![pla("0", "00FF00FF")])}));
        assert_eq!(c.ams_trays[0].color.as_deref(), Some("00FF00"));
    }

    #[test]
    fn a_slot_being_read_keeps_its_previous_value() {
        let mut c = full();
        report(
            &mut c,
            json!({"tray_reading_bits": "1", "tray_exist_bits": "2",
                   "ams": unit(vec![json!({"id": "0"})])}),
        );
        assert_eq!(kinds(&c)[0], (0, "reported".to_owned()));
        assert_eq!(c.ams_trays[0].color.as_deref(), Some("FFFFFF"));
        report(&mut c, json!({"tray_reading_bits": "0"}));
        assert_eq!(kinds(&c)[0], (0, "empty".to_owned()));
    }

    #[test]
    fn only_a_full_ams_reports_how_much_is_left() {
        let tray = json!({"tray_exist_bits": "1", "ams": unit(vec![json!({
            "id": "0", "tray_type": "PLA", "remain": 50,
            "tray_uuid": "0123456789ABCDEF0123456789ABCDEF"})])});
        for (serial, want) in [("01P00A000000000", Some(50)), ("03900A000000000", None)] {
            let mut c = CachedStatus::default();
            c.set_serial(serial);
            report(&mut c, tray.clone());
            assert_eq!(
                c.to_printer_status().ams_trays[0].remaining,
                want,
                "{serial}"
            );
        }
    }

    #[test]
    fn half_a_tray_on_an_unknown_slot_says_nothing() {
        let mut c = CachedStatus::default();
        report(
            &mut c,
            json!({"ams": unit(vec![json!({"id": "1", "remain": 50})])}),
        );
        assert!(c.tray_identity.is_empty());
    }

    #[test]
    fn an_rfid_tray_carries_its_tag_weight_and_name() {
        let mut c = CachedStatus::default();
        report(
            &mut c,
            json!({"tray_exist_bits": "1", "ams": unit(vec![json!({
                "id": "0", "tray_type": "PLA", "tray_color": "FFFFFFFF", "remain": 73,
                "tray_uuid": "0123456789ABCDEF0123456789ABCDEF", "tray_weight": "1000",
                "tray_sub_brands": "PLA Basic", "tray_info_idx": "GFA00"})])}),
        );
        let i = &c.tray_identity[0];
        assert_eq!(i.identity, "rfid");
        assert_eq!(i.weight_g, Some(1000));
        assert_eq!(i.name.as_deref(), Some("PLA Basic"));
        assert_eq!(c.ams_trays[0].remaining, Some(73));
    }
}

#[cfg(test)]
mod ams_write_tests {
    use super::*;
    use serde_json::json;

    fn config(developer_mode: bool, pool: SqlitePool) -> BambuConfig {
        BambuConfig {
            printer_id: 1,
            host: "192.0.2.1".into(),
            serial: "03900TEST".into(),
            access_code: "00000000".into(),
            tls_fingerprint: None,
            pool,
            firmware: None,
            developer_mode,
        }
    }

    fn setting(slot: u32) -> AmsSlotSetting {
        AmsSlotSetting {
            slot,
            tray_info_idx: "GFG99".into(),
            tray_type: "PETG".into(),
            color: "0086d6".into(),
            nozzle_temp_min: 220,
            nozzle_temp_max: 270,
        }
    }

    fn driver(developer_mode: bool) -> Arc<BambuDriver> {
        let pool = SqlitePool::connect_lazy("sqlite::memory:").expect("pool");
        let (bus, _) = broadcast::channel(4);
        let d = BambuDriver::new(config(developer_mode, pool), Arc::new(bus));
        d.online.store(true, Ordering::SeqCst);
        Arc::new(d)
    }

    /// The connection loop is stood in for by this test: nothing goes on a network.
    #[tokio::test]
    async fn setting_a_slot_publishes_ams_filament_setting() {
        let d = driver(true);
        let sender = Arc::clone(&d);
        let task = tokio::spawn(async move { sender.set_ams_filament(setting(6)).await });
        let out = d.cmd_rx.lock().await.recv().await.expect("published");
        let _ = out.done.send(Ok(()));
        let mut p = out.payload;
        let id = p["print"]["sequence_id"].as_str().expect("id").to_owned();
        p["print"]["sequence_id"] = json!("0");
        assert_eq!(
            p,
            json!({"print": {"sequence_id": "0", "command": "ams_filament_setting",
                "ams_id": 1, "tray_id": 2, "tray_info_idx": "GFG99", "tray_color": "0086D6FF",
                "nozzle_temp_min": 220, "nozzle_temp_max": 270, "tray_type": "PETG"}})
        );
        let reply = ctl::parse_reply(&json!({"print": {"command": "ams_filament_setting",
            "sequence_id": id, "result": "success"}}))
        .expect("reply");
        if let Some(tx) = d.pending.lock().await.remove(&reply.sequence_id) {
            let _ = tx.send(reply);
        }
        task.await.expect("join").expect("sent");
    }

    #[tokio::test]
    async fn watch_only_printers_and_the_external_spool_get_nothing() {
        let watch_only = driver(false);
        assert!(watch_only.set_ams_filament(setting(0)).await.is_err());
        assert!(watch_only.cmd_rx.lock().await.try_recv().is_err());
        let d = driver(true);
        assert!(d.set_ams_filament(setting(254)).await.is_err());
        assert!(d.cmd_rx.lock().await.try_recv().is_err());
    }
}
