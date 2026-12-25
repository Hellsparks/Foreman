//! Event bus types for `/ws/events`.
//!
//! All events are broadcast on a `tokio::broadcast::Sender<ServerEvent>`.
//! Clients subscribe with a JSON `{"topics": [...], "printer_ids": [...]}` message;
//! the server uses [`SubscriptionFilter`] to decide which events to forward.
//!
//! Topic names:
//! - `printer.status`     — live printer state/temps/progress (Phase 2.3+)
//! - `printer.connection` — path switch, offline, online
//! - `attention.added`    — new attention item
//! - `attention.updated`  — attention item body/actions changed
//! - `attention.cleared`  — attention item dismissed
//! - `job`                — job start/end/cancel (stub until Phase 3.6)
//! - `transfer.started` / `transfer.progress` / `transfer.finished` — Library transfers
//! - `queue`              — a printer queue / the fleet queue / a plate flag changed (3.5)
//! - `device`             — device discovery/change (stub until Phase 4)
//!
//! Heartbeat has no topic and is always forwarded regardless of subscription.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

// ---------------------------------------------------------------------------
// Stub payload types (filled in by later phases)
// ---------------------------------------------------------------------------

/// Printer state (stub — will grow in Phase 2.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PrinterState {
    #[default]
    Idle,
    Printing,
    Paused,
    Error,
    Offline,
}

/// How the last print ended, as the firmware reported it (job engine, 3.6).
/// Set while the printer sits in its post-print state; cleared when a new print
/// starts or the printer is reset to standby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PrintEnd {
    Complete,
    Cancelled,
    Error,
}

/// Temperature reading for one heater.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TempReading {
    pub actual: f64,
    pub target: f64,
}

/// Fan speed readings (0–100 %).
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FanSpeeds {
    pub part_fan: Option<u8>,
    pub aux_fan: Option<u8>,
    pub chamber_fan: Option<u8>,
    pub heatbreak_fan: Option<u8>,
}

/// A single AMS / AMS-Lite tray.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AmsTray {
    /// Global slot index (ams_id * 4 + tray_id), or 254 for external spool.
    pub slot: u32,
    /// Hex colour string "RRGGBB" (alpha stripped).
    pub color: Option<String>,
    /// Material type, e.g. "PLA", "PETG".
    pub material: Option<String>,
    /// Remaining filament 0–100 %.
    pub remaining: Option<u8>,
}

/// What the AMS knows about the spool in one tray (doc 11 "identity"). Every slot the
/// printer has told about is listed, empty ones too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrayIdentity {
    /// Same numbering as [`AmsTray::slot`].
    pub slot: u32,
    /// `rfid`: a Bambu spool the AMS read (a unique tag); `reported`: material and
    /// colour only, as the user set them on the printer; `unset`: filament in the slot
    /// but no type set for it; `empty`: nothing in the slot.
    pub identity: String,
    /// The RFID tag's unique id (`tray_uuid`) for an `rfid` tray.
    pub tray_uuid: Option<String>,
    /// Bambu's filament preset id, e.g. "GFL99".
    #[serde(default)]
    pub tray_info_idx: Option<String>,
    /// Net filament weight of the spool, g (read from the tag).
    #[serde(default)]
    pub weight_g: Option<u32>,
    /// The filament's name, e.g. "PLA Basic" (`tray_sub_brands`).
    #[serde(default)]
    pub name: Option<String>,
}

/// A raw HMS (Health Management System) code from the printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HmsCode {
    pub attr: u32,
    pub code: u32,
}

/// Where a running Klipper print is in its G-code, for the live G-code view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GcodeProgress {
    /// The file, relative to the printer's gcodes root (`print_stats.filename`).
    pub file: String,
    /// Bytes of the file read so far (`virtual_sdcard.file_position`).
    #[ts(type = "number")]
    pub position: u64,
    /// Toolhead position in the file's own coordinates, mm (live position less the
    /// G-code offset).
    pub xyz: Option<(f64, f64, f64)>,
    /// The next stop in the file that waits for someone. None: none left, or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_pause: Option<NextPause>,
    /// Toolchanges behind the print and in the whole file. None until the file is read,
    /// and for a file without any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub toolchanges: Option<(u32, u32)>,
}

/// A pause or manual filament change ahead in the G-code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NextPause {
    /// Seconds of printing until it.
    pub in_secs: u32,
    /// It asks for another filament, not just a look.
    pub filament_change: bool,
    /// The colour to load, `#rrggbb`, when the slicer names it.
    pub colour: Option<String>,
}

/// A printer status snapshot with temps, progress, and job info.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterStatus {
    pub state: PrinterState,
    /// Nozzle temperature (extruder 0).
    pub nozzle: Option<TempReading>,
    /// Heated bed temperature.
    pub bed: Option<TempReading>,
    /// Print progress 0.0–1.0.
    pub progress: Option<f64>,
    /// Currently printing filename (if any).
    pub filename: Option<String>,
    /// Print duration in seconds so far.
    pub print_duration: Option<f64>,
    /// Display message from the printer (M117).
    pub display_message: Option<String>,
    /// Current layer number (Bambu; Klipper once the file is read).
    pub layer: Option<u32>,
    /// Total layers in print (Bambu; Klipper once the file is read).
    pub total_layers: Option<u32>,
    /// Estimated remaining time in seconds (Bambu; Klipper from the file's own times).
    pub remaining_time: Option<u32>,
    /// Fan speeds (Bambu).
    pub fans: Option<FanSpeeds>,
    /// AMS / AMS-Lite trays loaded (Bambu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ams_trays: Vec<AmsTray>,
    /// How the AMS identifies the spool in each loaded tray (Bambu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tray_identity: Vec<TrayIdentity>,
    /// Active HMS error codes (Bambu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hms_codes: Vec<HmsCode>,
    /// How the last print ended (Klipper `complete`/`cancelled`/`error`,
    /// Bambu `FINISH`/`FAILED`). None while printing or when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_end: Option<PrintEnd>,
    /// Firmware message for the last print (Klipper `print_stats.message`,
    /// Bambu `print_error` code), used as the job's error text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_message: Option<String>,
    /// Filament extruded by the current/last print, mm (Klipper `print_stats.filament_used`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filament_used_mm: Option<f64>,
    /// The host's per-tool filament estimate for the current/last job, mm (OctoPrint
    /// `/api/job` `filament.toolN.length`). Empty when the host doesn't report one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_estimates_mm: Vec<f64>,
    /// `print_end` is the driver's guess, not the printer's report (e.g. OctoPrint
    /// went idle without an end event). The job records its outcome as unknown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub print_end_guessed: bool,
    /// The printer waits for an answer on its own screen (PrusaLink ATTENTION: a
    /// dialog the API can't answer). Shown as "Waiting at the printer"; `state` stays
    /// paused during a print (idle without one), so job tracking is unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_at_printer: bool,
    /// The print is paused and this filament sensor sees no filament (Klipper
    /// `filament_switch_sensor` / `filament_motion_sensor`): runout or jam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub filament_runout: Option<String>,
    /// Filament pushed per tool by the current/last print, mm, counted exactly by
    /// Foreman from the G-code it streamed and the printer acknowledged (Marlin
    /// stream mode, `filament.usage = foreman_stream`). Empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_used_mm: Vec<f64>,
    /// Share of its own filament (0–1) each tool has used, read from the G-code up to
    /// where the printer is (Klipper). `progress` is time, which filament doesn't follow.
    /// Stays after the print ends, for the closing deduction; empty when unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_progress: Vec<f64>,
    /// Foreman is streaming this print line by line: it stops if the server stops.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub streamed_by_foreman: bool,
    /// A dialog on the printer's screen that Foreman can answer (Prusa printers
    /// linked through Foreman Connect): its text and buttons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dialog: Option<Box<PrinterDialog>>,
    /// The filament type the printer itself says is loaded (Prusa: PrusaLink
    /// `telemetry.material`), apart from Foreman's spool assignment. `Some("")`:
    /// it reports none loaded (`---`); None: it doesn't say. A Prusa checks the
    /// file's filament against this at print start (dialog 13805).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub printer_material: Option<String>,
    /// Set while a Klipper print is running or paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gcode: Option<Box<GcodeProgress>>,
    /// Toolhead position and homed axes, where the printer reports either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub motion: Option<Box<Motion>>,
    /// What a printer reports beyond one nozzle and a bed: each nozzle of a
    /// multi-nozzle printer, the chamber, AMS units (Bambu X2D / H2D / X1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub machine: Option<Box<MachineReadings>>,
}

/// Readings past one nozzle and a bed. Empty parts: the printer doesn't report them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MachineReadings {
    /// Every nozzle, when the printer has more than one. `PrinterStatus::nozzle`
    /// stays the active one.
    pub nozzles: Vec<NozzleReading>,
    /// Chamber temperature; `target` 0 when the chamber isn't heated.
    pub chamber: Option<TempReading>,
    /// One entry per AMS unit that reports its climate.
    pub ams_units: Vec<AmsUnitReading>,
    /// External spool holders the printer lists, loaded or not (Bambu `vir_slot`:
    /// 255 the right nozzle's, 254 the left's).
    pub external_slots: Vec<u32>,
    /// The printer's lights (Bambu `lights_report`).
    pub lights: Vec<LightReading>,
}

/// One light on the printer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LightReading {
    /// What `set_light` takes as `node` (`chamber_light`, `work_light`).
    pub node: String,
    pub label: String,
    /// `on`, `off` or `flashing`, as the printer says.
    pub mode: String,
    /// An RGB light (Klipper `neopixel`, `led`, `dotstar`, ...): it takes a colour.
    #[serde(default)]
    pub rgb: bool,
    /// Its colour now, `RRGGBB` (first LED of the chain), when it reports one.
    #[serde(default)]
    pub color: Option<String>,
}

/// One nozzle of a multi-nozzle printer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NozzleReading {
    /// The printer's index (Bambu: 0 right, 1 left).
    pub index: u32,
    /// How the printer names it (`Right`, `Left`).
    pub label: String,
    pub actual: f64,
    pub target: f64,
    /// The nozzle printing now.
    pub active: bool,
    pub diameter: Option<f64>,
    /// Bambu nozzle code (e.g. `HS01`: hardened steel, high flow).
    pub kind: Option<String>,
}

/// The climate of one AMS unit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AmsUnitReading {
    /// The unit's index (its slots are `unit * 4 ..`).
    pub unit: u32,
    /// Relative humidity, %.
    pub humidity: Option<u8>,
    /// Bambu's coarse humidity level (1-5), for units that don't report a %.
    pub humidity_level: Option<u8>,
    /// Temperature inside the unit, °C.
    pub temp: Option<f64>,
    /// Minutes of drying left; None or 0 when not drying.
    pub drying_minutes_left: Option<u32>,
}

/// Where the toolhead is and which axes are homed, as far as the printer says.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Motion {
    /// X, Y, Z in mm (Klipper: the G-code position). None per axis: not reported.
    pub position: [Option<f64>; 3],
    /// Klipper's G90 (true) / G91 (false) mode; None elsewhere.
    pub absolute: Option<bool>,
    /// X, Y, Z homed. None: the printer doesn't say.
    pub homed: Option<[bool; 3]>,
}

/// A dialog shown on the printer's own screen, answerable from Foreman.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterDialog {
    pub id: u32,
    /// Prusa error / dialog code (e.g. `"13805"`).
    pub code: Option<String>,
    /// As the printer sent them; for a code-only dialog, from Prusa's error-code
    /// list (`crate::prusa_errors`) when the code is in it.
    pub title: Option<String>,
    pub text: Option<String>,
    /// Button names as the printer sends them (e.g. `"Continue"`, `"Ok"`).
    pub buttons: Vec<String>,
    /// Prusa's help page for the code (`https://help.prusa3d.com/en/<code>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub help_url: Option<String>,
}

impl PrinterDialog {
    /// Fill a missing title and text from Prusa's error-code list, and the help
    /// link, from the code. What the printer sent is kept.
    pub fn describe(&mut self) {
        let Some(code) = self.code.clone() else {
            return;
        };
        self.help_url = Some(crate::prusa_errors::help_url(&code));
        if self.title.is_some() && self.text.is_some() {
            return;
        }
        if let Some(e) = crate::prusa_errors::lookup(&code) {
            self.title = self.title.take().or(Some(e.title));
            self.text = self.text.take().or(Some(e.text));
        }
    }

    /// One line for people: title and text, else "Printer message #<code>".
    pub fn summary(&self) -> String {
        let parts: Vec<&str> = [self.title.as_deref(), self.text.as_deref()]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect();
        match (parts.is_empty(), self.code.as_deref()) {
            (false, _) => parts.join(": "),
            (true, Some(code)) => format!("Printer message #{code}"),
            (true, None) => "A message on the printer's screen".to_owned(),
        }
    }
}

/// What triggered a connection event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionEventKind {
    PathSwitched,
    Offline,
    Online,
}

/// A printer connection change.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConnectionEvent {
    pub kind: ConnectionEventKind,
    /// Name of the now-active path (e.g. `"Tailscale"`), if applicable.
    pub active_path: Option<String>,
}

/// Lightweight attention item carried in events (full record lives in the DB).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AttentionItemEvent {
    pub id: i64,
    pub printer_id: Option<i64>,
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
}

/// Lifecycle of a Library transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl TransferState {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// One copy/move between two Library locations (Library, a printer's G-code storage).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferInfo {
    pub id: String,
    /// Name of the copied item (`folder/` for folders).
    pub name: String,
    /// `copy` or `move`.
    pub mode: String,
    /// Human route, e.g. `Library → HellV0` or `HellV0 → Foreman → Voron`.
    pub route: String,
    /// Final path at the destination (relative to its root).
    pub dest_path: String,
    /// Bytes moved so far over all legs (printer→printer counts download + upload).
    #[ts(type = "number")]
    pub bytes_done: u64,
    #[ts(type = "number")]
    pub bytes_total: u64,
    pub state: TransferState,
    pub error: Option<String>,
    /// Non-fatal remark, e.g. STL files skipped inside a folder.
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// ServerEvent
// ---------------------------------------------------------------------------

/// A single event broadcast on `/ws/events`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
// `PrinterStatus` is by far the biggest and also by far the most sent: boxing it
// would only add an allocation per event.
#[allow(clippy::large_enum_variant)]
pub enum ServerEvent {
    /// Sent every 10 s so clients can detect a dropped connection.
    Heartbeat {
        timestamp: DateTime<Utc>,
    },

    // ----- printer events -----
    PrinterStatus {
        printer_id: i64,
        status: PrinterStatus,
    },
    PrinterConnection {
        printer_id: i64,
        event: ConnectionEvent,
    },

    // ----- attention events -----
    AttentionAdded {
        item: AttentionItemEvent,
    },
    AttentionUpdated {
        item: AttentionItemEvent,
    },
    AttentionCleared {
        item_id: i64,
        printer_id: Option<i64>,
    },

    // ----- stubs (data filled in later phases) -----
    /// Job lifecycle event (Phase 3.6).
    Job {
        printer_id: Option<i64>,
        #[ts(type = "unknown")]
        payload: serde_json::Value,
    },
    /// File transfer queued/started.
    TransferStarted {
        transfer: TransferInfo,
    },
    /// File transfer progress (throttled).
    TransferProgress {
        transfer: TransferInfo,
    },
    /// File transfer done, failed or cancelled.
    TransferFinished {
        transfer: TransferInfo,
    },
    /// A queue changed (item added/moved/removed/dispatched/finished) or a printer's
    /// plate flag changed. `printer_id` is the lane (None = fleet queue or several).
    /// Clients refetch `GET /api/queue`.
    QueueChanged {
        printer_id: Option<i64>,
    },
    /// The spool loaded in a printer slot changed (from Foreman, Mainsail, or the
    /// printer itself). Clients refetch `GET /api/printers/{id}/spools`.
    SpoolLoaded {
        printer_id: i64,
        tool: u32,
        #[ts(type = "number | null")]
        spool_id: Option<i64>,
    },
    /// A Klipper printer's Shake&Tune results changed (or it just connected).
    ShakeTuneChanged {
        printer_id: i64,
    },
    /// New Shake&Tune runs were copied. Clients refetch `GET /api/shaketune/runs`.
    ShakeTuneArchived {
        printer_id: i64,
    },
    /// A slice job changed state or progressed (throttled). Clients refetch nothing:
    /// the job is in the event.
    SliceJob {
        job: crate::slicer::job::SliceJobInfo,
    },
    /// Device discovery / change (Phase 4).
    Device {
        printer_id: Option<i64>,
        #[ts(type = "unknown")]
        payload: serde_json::Value,
    },
}

impl ServerEvent {
    /// `attention.added` for a newly raised item, `attention.updated` when
    /// `repo::attention::raise` reused an open one.
    pub fn attention_raised(created: bool, item: AttentionItemEvent) -> Self {
        if created {
            ServerEvent::AttentionAdded { item }
        } else {
            ServerEvent::AttentionUpdated { item }
        }
    }

    pub fn heartbeat() -> Self {
        ServerEvent::Heartbeat {
            timestamp: Utc::now(),
        }
    }

    /// The topic string for this event, or `None` for heartbeat (always forwarded).
    pub fn topic(&self) -> Option<&'static str> {
        match self {
            ServerEvent::Heartbeat { .. } => None,
            ServerEvent::PrinterStatus { .. } => Some("printer.status"),
            ServerEvent::PrinterConnection { .. } => Some("printer.connection"),
            ServerEvent::AttentionAdded { .. } => Some("attention.added"),
            ServerEvent::AttentionUpdated { .. } => Some("attention.updated"),
            ServerEvent::AttentionCleared { .. } => Some("attention.cleared"),
            ServerEvent::Job { .. } => Some("job"),
            ServerEvent::TransferStarted { .. } => Some("transfer.started"),
            ServerEvent::TransferProgress { .. } => Some("transfer.progress"),
            ServerEvent::TransferFinished { .. } => Some("transfer.finished"),
            ServerEvent::QueueChanged { .. } => Some("queue"),
            ServerEvent::SpoolLoaded { .. } => Some("spool"),
            ServerEvent::Device { .. } => Some("device"),
            ServerEvent::SliceJob { .. } => Some("slice"),
            ServerEvent::ShakeTuneChanged { .. } | ServerEvent::ShakeTuneArchived { .. } => {
                Some("shaketune")
            }
        }
    }

    /// The printer this event concerns, if any.
    pub fn printer_id(&self) -> Option<i64> {
        match self {
            ServerEvent::PrinterStatus { printer_id, .. } => Some(*printer_id),
            ServerEvent::PrinterConnection { printer_id, .. } => Some(*printer_id),
            ServerEvent::AttentionAdded { item } => item.printer_id,
            ServerEvent::AttentionUpdated { item } => item.printer_id,
            ServerEvent::AttentionCleared { printer_id, .. } => *printer_id,
            ServerEvent::Job { printer_id, .. } => *printer_id,
            ServerEvent::Device { printer_id, .. } => *printer_id,
            ServerEvent::QueueChanged { printer_id } => *printer_id,
            ServerEvent::SpoolLoaded { printer_id, .. } => Some(*printer_id),
            ServerEvent::ShakeTuneChanged { printer_id } => Some(*printer_id),
            ServerEvent::ShakeTuneArchived { printer_id } => Some(*printer_id),
            ServerEvent::SliceJob { job } => job.printer_id,
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// SubscriptionFilter
// ---------------------------------------------------------------------------

/// Client-side subscription state used to filter events before forwarding.
///
/// An empty `topics` list means **all topics** are accepted.
/// An empty `printer_ids` list means **all printers** are accepted.
#[derive(Debug, Clone, Default, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct SubscriptionFilter {
    /// Topic allowlist.  Empty = accept everything.
    #[serde(default)]
    pub topics: Vec<String>,
    /// Printer-id allowlist.  Empty = accept all printers.
    #[serde(default)]
    pub printer_ids: Vec<i64>,
}

impl SubscriptionFilter {
    /// Return `true` if `event` should be forwarded to this subscriber.
    pub fn matches(&self, event: &ServerEvent) -> bool {
        // Heartbeat always passes through regardless of subscription.
        let topic = match event.topic() {
            None => return true,
            Some(t) => t,
        };

        // Topic check: empty list = wildcard.
        let topic_ok = self.topics.is_empty() || self.topics.iter().any(|t| t.as_str() == topic);

        // Printer-id check: empty list = wildcard; events with no printer always pass.
        let printer_ok = self.printer_ids.is_empty()
            || match event.printer_id() {
                None => true,
                Some(id) => self.printer_ids.contains(&id),
            };

        topic_ok && printer_ok
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;

    fn status_event(printer_id: i64) -> ServerEvent {
        ServerEvent::PrinterStatus {
            printer_id,
            status: PrinterStatus {
                state: PrinterState::Idle,
                nozzle: None,
                bed: None,
                progress: None,
                filename: None,
                print_duration: None,
                display_message: None,
                layer: None,
                total_layers: None,
                remaining_time: None,
                fans: None,
                ams_trays: Vec::new(),
                hms_codes: Vec::new(),
                ..Default::default()
            },
        }
    }

    fn attention_event() -> ServerEvent {
        ServerEvent::AttentionAdded {
            item: AttentionItemEvent {
                id: 1,
                printer_id: Some(2),
                kind: "print_finished".to_owned(),
                title: "Plate ready".to_owned(),
                body: None,
            },
        }
    }

    // ----- SubscriptionFilter unit tests -----

    #[test]
    fn heartbeat_always_passes() {
        let filter = SubscriptionFilter {
            topics: vec!["printer.status".to_owned()],
            printer_ids: vec![99],
        };
        assert!(filter.matches(&ServerEvent::heartbeat()));
    }

    #[test]
    fn empty_filter_passes_everything() {
        let filter = SubscriptionFilter::default();
        assert!(filter.matches(&status_event(1)));
        assert!(filter.matches(&ServerEvent::heartbeat()));
        assert!(filter.matches(&attention_event()));
    }

    #[test]
    fn topic_filter_blocks_other_topics() {
        let filter = SubscriptionFilter {
            topics: vec!["printer.status".to_owned()],
            printer_ids: vec![],
        };
        assert!(filter.matches(&status_event(1)));
        assert!(!filter.matches(&attention_event()));
    }

    #[test]
    fn printer_id_filter_blocks_other_printers() {
        let filter = SubscriptionFilter {
            topics: vec![],
            printer_ids: vec![1],
        };
        assert!(filter.matches(&status_event(1)));
        assert!(!filter.matches(&status_event(2)));
    }

    #[test]
    fn events_without_printer_pass_printer_filter() {
        // A Transfer event has no printer_id — should pass any printer_id filter.
        let filter = SubscriptionFilter {
            topics: vec![],
            printer_ids: vec![42],
        };
        let ev = ServerEvent::TransferProgress {
            transfer: TransferInfo {
                id: "t".into(),
                name: "a.gcode".into(),
                mode: "copy".into(),
                route: "Library → P".into(),
                dest_path: "a.gcode".into(),
                bytes_done: 1,
                bytes_total: 2,
                state: TransferState::Running,
                error: None,
                note: None,
                created_at: Utc::now(),
            },
        };
        assert!(filter.matches(&ev));
    }

    // ----- Broadcast channel integration test -----
    // "publish → subscribed client receives, unsubscribed client doesn't"

    #[tokio::test]
    async fn subscribed_receives_unsubscribed_does_not() {
        let (tx, _) = broadcast::channel::<ServerEvent>(16);

        // subscribed: wants "printer.status" for printer 1
        let subscribed_filter = SubscriptionFilter {
            topics: vec!["printer.status".to_owned()],
            printer_ids: vec![1],
        };
        let mut subscribed_rx = tx.subscribe();

        // unsubscribed: different topic (attention only)
        let unsubscribed_filter = SubscriptionFilter {
            topics: vec!["attention.added".to_owned()],
            printer_ids: vec![],
        };
        let mut unsubscribed_rx = tx.subscribe();

        // Publish a printer.status event for printer 1.
        let ev = status_event(1);
        tx.send(ev.clone()).expect("send");

        // Both receivers get the raw event from the channel…
        let raw1 = subscribed_rx.recv().await.expect("recv subscribed");
        let raw2 = unsubscribed_rx.recv().await.expect("recv unsubscribed");

        // …but only the subscribed filter passes it through.
        assert!(
            subscribed_filter.matches(&raw1),
            "subscribed filter should accept printer.status for printer 1"
        );
        assert!(
            !unsubscribed_filter.matches(&raw2),
            "unsubscribed filter should reject printer.status (wants attention.added)"
        );
    }
}
