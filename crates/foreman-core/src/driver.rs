//! PrinterDriver trait — the interface every firmware driver implements.
//!
//! Phase 2.3: trait + Moonraker driver. OctoPrint / Duet / Bambu follow later.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{error::AppError, events::PrinterStatus};

// ---------------------------------------------------------------------------
// Capabilities (returned by probe)
// ---------------------------------------------------------------------------

/// Static capabilities discovered from a printer on first connect.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterCapabilities {
    /// Bed dimensions in mm (x, y).
    pub bed_size: Option<(f64, f64)>,
    /// Number of extruders (typically 1).
    pub extruder_count: u32,
    /// List of webcam URLs discovered from the firmware.
    pub webcams: Vec<WebcamInfo>,
    /// Available macro names (Klipper gcode_macro, etc.).
    pub macros: Vec<String>,
    /// Klipper version string, if available.
    pub firmware_version: Option<String>,
    /// Hostname reported by the firmware.
    pub hostname: Option<String>,
    /// Nozzle diameter in mm (Bambu).
    pub nozzle_diameter: Option<f64>,
    /// Number of AMS tray slots available (4 per AMS unit).
    pub ams_slot_count: Option<u32>,
    /// Camera type: "basic", "ai", or None.
    pub camera_type: Option<String>,
    /// Printer model string derived from serial prefix (Bambu).
    pub printer_model: Option<String>,
    /// Moonraker's `[spoolman]` link: Some(true) when Moonraker reports it is
    /// connected to a Spoolman server (it then reports filament use itself).
    /// None when the component is not configured or unknown.
    #[serde(default)]
    pub spoolman_connected: Option<bool>,
    /// The Spoolman server Moonraker's `[spoolman]` section points at (`server.config`),
    /// as written there. None when not configured or not read yet.
    #[serde(default)]
    pub spoolman_url: Option<String>,
    /// Moonraker's active spool id (`server.spoolman.get_spool_id`).
    #[serde(default)]
    #[ts(type = "number | null")]
    pub spoolman_spool_id: Option<i64>,
    /// Highest nozzle temperature, °C (Klipper `extruder.max_temp`; Bambu by model).
    #[serde(default)]
    pub max_nozzle_temp: Option<f64>,
    /// Enclosed build chamber: Some(false) for known open-frame printers, None = unknown.
    #[serde(default)]
    pub enclosed: Option<bool>,
    /// Spool plugins on the printer host (OctoPrint), as the driver read them.
    /// The server classifies them with `host_spool::classify`.
    #[serde(default)]
    pub host_spool_plugins: Vec<crate::host_spool::HostSpoolPlugin>,
    /// Klippain Shake&Tune (`[shaketune]` in the Klipper config), if installed.
    #[serde(default)]
    pub shaketune: Option<ShakeTuneCaps>,
}

/// The `[shaketune]` settings Foreman needs (with Shake&Tune's defaults).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShakeTuneCaps {
    pub result_folder: String,
    pub number_of_results_to_keep: u32,
    /// False = the printer deletes the raw recording after drawing the graph.
    pub keep_raw_data: bool,
    pub show_macros_in_webui: bool,
    pub max_freq: f64,
    /// `[printer] kinematics`.
    pub kinematics: Option<String>,
    /// `[printer] square_corner_velocity`, which the shaper fit depends on.
    #[serde(default)]
    pub square_corner_velocity: Option<f64>,
}

/// A webcam discovered via the firmware API.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WebcamInfo {
    pub name: String,
    pub stream_url: Option<String>,
    pub snapshot_url: Option<String>,
}

// ---------------------------------------------------------------------------
// Command types (trait method arguments)
// ---------------------------------------------------------------------------

/// A command that can be sent to a printer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrinterCommand {
    /// Pause the current print.
    Pause,
    /// Resume a paused print.
    Resume,
    /// Cancel the current print.
    Cancel,
    /// Set extruder target temperature.
    SetNozzleTemp { target: f64 },
    /// Set one nozzle's target on a multi-nozzle printer (Bambu X2D / H2D: 0 right,
    /// 1 left).
    SetToolTemp { tool: u32, target: f64 },
    /// Set the chamber heater's target (0: off).
    SetChamberTemp { target: f64 },
    /// Set bed target temperature.
    SetBedTemp { target: f64 },
    /// Home axes. Empty = home all.
    Home { axes: Vec<String> },
    /// Jog relative to current position.
    Jog {
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        speed: Option<f64>,
    },
    /// Babystep Z offset (SET_GCODE_OFFSET Z_ADJUST=N MOVE=1).
    BabyStep { offset: f64 },
    /// Motors off (M84).
    MotorsOff,
    /// Extrude or retract filament (relative E move).
    Extrude { length: f64, speed: f64 },
    /// Toggle light (output_pin or LED named "light").
    SetLight {
        brightness: f64,
        /// Which light, where a printer has several (Bambu `chamber_light`,
        /// `work_light`). None: the printer's main one.
        #[serde(default)]
        node: Option<String>,
        /// RGB lights: the colour, `RRGGBB`, scaled by `brightness`.
        #[serde(default)]
        color: Option<String>,
    },
    /// Execute a named macro.
    Macro { name: String },
    /// Send raw G-code.
    Gcode { command: String },
    /// Emergency stop.
    EmergencyStop,
    /// Press a button on the dialog shown on the printer's screen (Prusa printers
    /// linked through Foreman Connect).
    DialogAction { dialog_id: u32, button: String },
    /// Print speed preset 1-4: silent, standard, sport, ludicrous (Bambu).
    SetSpeedLevel { level: u8 },
    /// Fan speed, 0-100 %. `fan`: `part`, `aux` or `chamber` (Bambu).
    SetFan { fan: String, percent: u8 },
}

/// How a print is started, beyond the file: what a Bambu needs (`project_file`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOptions {
    /// Plate of a multi-plate 3MF (1-based). `None` = 1.
    pub plate: Option<u32>,
    /// File filament index → slot (AMS `ams_id * 4 + tray`, 254 = external spool).
    /// Empty = match by what is loaded.
    pub slots: Vec<(u32, u32)>,
    /// Auto bed levelling before the print.
    pub bed_levelling: bool,
    /// Flow calibration before the print.
    pub flow_cali: bool,
    /// Record a timelapse.
    pub timelapse: bool,
    /// Bambu: MD5 of the file being started (hex). A `project_file` always carries it.
    pub md5: Option<String>,
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            plate: None,
            slots: Vec::new(),
            bed_levelling: true,
            flow_cali: false,
            timelapse: false,
            md5: None,
        }
    }
}

/// What an AMS slot is told is in it (Bambu `ams_filament_setting`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmsSlotSetting {
    /// `ams_id * 4 + tray`.
    pub slot: u32,
    /// Bambu filament preset id, e.g. `GFL99` (generic PLA).
    pub tray_info_idx: String,
    /// "PLA", "PETG-CF".
    pub tray_type: String,
    /// `RRGGBB`.
    pub color: String,
    pub nozzle_temp_min: u32,
    pub nozzle_temp_max: u32,
}

/// A file entry on the printer's storage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterFile {
    pub path: String,
    pub size: Option<u64>,
    pub modified: Option<f64>,
}

// ---------------------------------------------------------------------------
// PrinterDriver trait
// ---------------------------------------------------------------------------

/// The core printer driver interface.
///
/// Each firmware type (Moonraker, OctoPrint, Duet, Bambu) implements this.
/// The driver manager spawns one driver per printer and calls these methods.
///
/// `status_stream` is not a method — instead, the driver is given a broadcast
/// sender at construction time and publishes `PrinterStatus` updates to it.
#[async_trait]
pub trait PrinterDriver: Send + Sync + 'static {
    /// Connect to the printer. Returns capabilities on success.
    async fn connect(&self) -> Result<PrinterCapabilities, AppError>;

    /// Disconnect cleanly.
    async fn disconnect(&self) -> Result<(), AppError>;

    /// Probe the printer for static capabilities (bed size, extruders, etc.).
    /// May be called after connect to refresh.
    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError>;

    /// Send a command to the printer.
    async fn send_command(&self, cmd: PrinterCommand) -> Result<(), AppError>;

    /// List files on the printer's storage.
    async fn list_files(&self, path: Option<&str>) -> Result<Vec<PrinterFile>, AppError>;

    /// Upload a file to the printer's storage.
    async fn upload_file(&self, path: &str, data: Vec<u8>) -> Result<(), AppError>;

    /// Delete a file on the printer's storage.
    async fn delete_file(&self, path: &str) -> Result<(), AppError>;

    /// Start printing a file already on the printer.
    async fn start_print(&self, path: &str) -> Result<(), AppError>;

    /// [`start_print`](Self::start_print) with the options Send collected (plate, filament
    /// slots, levelling...). Drivers that have none ignore them.
    async fn start_print_with(&self, path: &str, opts: &StartOptions) -> Result<(), AppError> {
        let _ = opts;
        self.start_print(path).await
    }

    /// Get the current status snapshot.
    async fn current_status(&self) -> Result<PrinterStatus, AppError>;

    /// Set (or clear with `None`) the spool loaded in `tool`.
    /// Klipper: Moonraker's active spool. Drivers that can't do it return NotImplemented.
    async fn set_active_spool(&self, tool: u32, spool_id: Option<i64>) -> Result<(), AppError> {
        let _ = (tool, spool_id);
        Err(AppError::NotImplemented(
            "this printer can't change its loaded spool from Foreman".into(),
        ))
    }

    /// Tell an AMS slot which filament is in it. Bambu only.
    async fn set_ams_filament(&self, setting: AmsSlotSetting) -> Result<(), AppError> {
        let _ = setting;
        Err(AppError::NotImplemented(
            "this printer has no AMS slot settings".into(),
        ))
    }

    /// G-code storage as a Library location (`None` = not browsable from the Library).
    fn storage(&self) -> Option<std::sync::Arc<dyn crate::storage::PrinterStorage>> {
        None
    }
}
