//! Domain types for the Foreman-native database (Phase 2+).
//!
//! Every DTO the frontend consumes is marked `#[ts(export)]` so `cargo gen-types`
//! writes the corresponding TypeScript file into `frontend/src/api/types/`.
//!
//! Columns are intentionally minimal — only what sections 2.1–2.8 of doc 05 require.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

// ---------------------------------------------------------------------------
// Firmware kind
// ---------------------------------------------------------------------------

/// The printer firmware / connection protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareKind {
    Moonraker,
    Octoprint,
    Bambu,
    Duet,
    /// Prusa printers with Prusa firmware (MK4, MK3.9, XL, MINI, CORE One) over
    /// PrusaLink's own HTTP API.
    Prusalink,
    /// Marlin firmware over a raw TCP socket (a serial-to-network bridge such as
    /// ESP3D / ser2net, or the Marlin simulator): Foreman streams G-code line by
    /// line, or starts files on the printer's SD card. Settings in [`MarlinSettings`].
    MarlinTcp,
}

// ---------------------------------------------------------------------------
// Marlin settings
// ---------------------------------------------------------------------------

/// How Foreman prints on a Marlin printer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum MarlinPrintMode {
    /// Foreman sends the file line by line (the server must keep running).
    #[default]
    Stream,
    /// The file is on the printer's SD card; the printer runs it itself.
    Sd,
}

/// What Marlin can't report reliably (bed size, nozzle) and how Foreman prints on it.
/// Set when the printer is added, from a model preset or by hand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MarlinSettings {
    /// Preset key ([`MARLIN_PRESETS`]) or None for a custom printer.
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<String>,
    /// Bed size, mm.
    pub bed_x: f64,
    pub bed_y: f64,
    /// Build height, mm.
    #[serde(default)]
    #[ts(optional)]
    pub bed_z: Option<f64>,
    /// Nozzle diameter, mm.
    pub nozzle_diameter: f64,
    #[serde(default)]
    pub print_mode: MarlinPrintMode,
    /// Sent after a streamed print stops sending on pause (e.g. park the head).
    /// None or blank: nothing extra.
    #[serde(default)]
    #[ts(optional)]
    pub pause_gcode: Option<String>,
    /// Sent before streaming continues on resume (e.g. unpark). None: nothing.
    #[serde(default)]
    #[ts(optional)]
    pub resume_gcode: Option<String>,
    /// Sent after a streamed print stops on cancel. None: [`MARLIN_CANCEL_GCODE`].
    #[serde(default)]
    #[ts(optional)]
    pub cancel_gcode: Option<String>,
}

/// Cancel G-code when none is set: heaters off, part fan off, lift Z, park X/Y,
/// motors off.
pub const MARLIN_CANCEL_GCODE: &str = "M104 S0\nM140 S0\nM107\nG91\nG1 Z10 F600\nG90\nG28 X Y\nM84";

/// A Marlin printer model Foreman knows the build volume of.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct MarlinPreset {
    pub key: &'static str,
    pub name: &'static str,
    pub bed_x: f64,
    pub bed_y: f64,
    pub bed_z: f64,
    pub nozzle_diameter: f64,
}

const fn preset(
    key: &'static str,
    name: &'static str,
    bed_x: f64,
    bed_y: f64,
    bed_z: f64,
) -> MarlinPreset {
    MarlinPreset {
        key,
        name,
        bed_x,
        bed_y,
        bed_z,
        nozzle_diameter: 0.4,
    }
}

/// Model presets for Add printer (makers' published build volumes).
pub const MARLIN_PRESETS: &[MarlinPreset] = &[
    preset(
        "ender3",
        "Creality Ender-3 / Ender-3 Pro",
        220.0,
        220.0,
        250.0,
    ),
    preset("ender3v2", "Creality Ender-3 V2", 220.0, 220.0, 250.0),
    preset("ender3s1", "Creality Ender-3 S1", 220.0, 220.0, 270.0),
    preset("ender5", "Creality Ender-5", 220.0, 220.0, 300.0),
    preset("cr10", "Creality CR-10", 300.0, 300.0, 400.0),
    preset("i3mega", "Anycubic i3 Mega", 210.0, 210.0, 205.0),
    preset("sidewinder", "Artillery Sidewinder X1", 300.0, 300.0, 400.0),
    preset("mk3s", "Prusa i3 MK3S (Marlin)", 250.0, 210.0, 210.0),
];

impl MarlinSettings {
    /// Settings from a preset key (Stream mode, default G-code).
    pub fn from_preset(key: &str) -> Option<Self> {
        let p = MARLIN_PRESETS.iter().find(|p| p.key == key)?;
        Some(Self {
            model: Some(p.key.to_owned()),
            bed_x: p.bed_x,
            bed_y: p.bed_y,
            bed_z: Some(p.bed_z),
            nozzle_diameter: p.nozzle_diameter,
            print_mode: MarlinPrintMode::Stream,
            pause_gcode: None,
            resume_gcode: None,
            cancel_gcode: None,
        })
    }

    /// The preset's display name, if this is one.
    pub fn model_name(&self) -> Option<&'static str> {
        let key = self.model.as_deref()?;
        MARLIN_PRESETS.iter().find(|p| p.key == key).map(|p| p.name)
    }

    /// What doesn't make sense (None = fine).
    pub fn problem(&self) -> Option<String> {
        let ok = |v: f64| v.is_finite() && v > 0.0 && v <= 2000.0;
        if !ok(self.bed_x) || !ok(self.bed_y) || self.bed_z.is_some_and(|z| !ok(z)) {
            return Some("bed size must be between 0 and 2000 mm".into());
        }
        if !(self.nozzle_diameter > 0.05 && self.nozzle_diameter <= 3.0) {
            return Some("nozzle diameter must be between 0.05 and 3 mm".into());
        }
        None
    }

    /// The cancel G-code to send (the configured one, else the default).
    pub fn cancel_lines(&self) -> Vec<String> {
        gcode_lines(
            self.cancel_gcode
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(MARLIN_CANCEL_GCODE),
        )
    }

    pub fn pause_lines(&self) -> Vec<String> {
        gcode_lines(self.pause_gcode.as_deref().unwrap_or(""))
    }

    pub fn resume_lines(&self) -> Vec<String> {
        gcode_lines(self.resume_gcode.as_deref().unwrap_or(""))
    }
}

/// Non-empty G-code lines of a user's snippet, comments dropped.
fn gcode_lines(s: &str) -> Vec<String> {
    s.lines()
        .map(|l| l.split(';').next().unwrap_or("").trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

// ---------------------------------------------------------------------------
// Printer
// ---------------------------------------------------------------------------

/// A printer record as stored in the Foreman database.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Printer {
    pub id: i64,
    pub name: String,
    pub firmware: FirmwareKind,
    pub primary_url: Option<String>,
    /// Moonraker API key, OctoPrint API key, etc.
    pub api_key: Option<String>,
    /// Bambu serial number (e.g. `01P00C123456789`).
    pub serial_number: Option<String>,
    /// Bambu LAN access code (8-digit); PrusaLink: the HTTP Digest password.
    pub access_code: Option<String>,
    /// PrusaLink: the HTTP Digest user name (Prusa firmware: `maker`).
    #[serde(default)]
    pub username: Option<String>,
    /// Marlin over TCP: model, bed, nozzle, print mode, pause/cancel G-code.
    #[serde(default)]
    pub marlin: Option<MarlinSettings>,
    /// A camera set by hand (an IP camera beside a PrusaLink or Marlin printer, or
    /// any other): an HTTP JPEG snapshot or MJPEG stream URL. Used before the
    /// cameras the printer's own software reports.
    #[serde(default)]
    pub camera_url: Option<String>,
    /// Paired with Foreman Connect (a Prusa printer talks to Foreman as its
    /// Connect server: G-code, live telemetry, dialogs). Read-only.
    #[serde(default)]
    pub connect_linked: bool,
    /// TLS certificate SHA-256 fingerprint (TOFU pinning for Bambu/FTPS).
    pub tls_fingerprint: Option<String>,
    /// User-defined labels.
    pub tags: Vec<String>,
    pub hardened_nozzle: bool,
    /// Slicer printer-profile names that map to this printer (e.g. `["Voron V0 0.4mm"]`).
    pub slicer_profiles: Vec<String>,
    pub sort_order: i64,
    /// Consecutive health-check failures before switching to next path.
    pub fail_after_checks: i64,
    /// Seconds a higher-priority path must be healthy before returning to it.
    pub return_after_secs: i64,
    /// Whether the print bed is clear and ready for the next job.
    pub plate_clear: bool,
    /// Whether the scheduler should auto-start queue items on this printer.
    pub auto_start_from_queue: bool,
    /// Who reports filament use to Spoolman (3.6).
    pub usage_reporter: UsageReporter,
    /// Bambu Cloud account this printer belongs to (doc 07 §B); None = LAN only.
    #[ts(type = "number | null")]
    pub bambu_account_id: Option<i64>,
    /// Bambu: the firmware version the printer last reported (`get_version`, module
    /// `ota`). Control over LAN depends on it (docs/12).
    #[serde(default)]
    pub bambu_firmware: Option<String>,
    /// Bambu: the owner ticked "LAN Developer Mode" on the printer, which allows
    /// LAN control on firmware above the authorization cutoff.
    #[serde(default)]
    pub lan_developer_mode: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// How a stored password is shown back: never in full.
pub const SECRET_MASK: &str = "••••";

/// `••••` and the last two characters (all masked when it is short).
pub fn mask_secret(s: &str) -> String {
    let n = s.chars().count();
    if n < 8 {
        return SECRET_MASK.to_owned();
    }
    let tail: String = s.chars().skip(n - 2).collect();
    format!("{SECRET_MASK}{tail}")
}

/// A value the UI got from [`mask_secret`] and sent back unchanged.
pub fn is_masked(s: &str) -> bool {
    s.starts_with(SECRET_MASK)
}

impl Printer {
    /// For API answers: a PrusaLink password (in `access_code`) is masked. A Bambu
    /// access code is also shown on the printer's own screen and stays as it is.
    pub fn redacted(mut self) -> Self {
        if self.firmware == FirmwareKind::Prusalink {
            self.access_code = self
                .access_code
                .filter(|c| !c.is_empty())
                .map(|c| mask_secret(&c));
        }
        // A camera URL's `user:password@` password is masked too.
        self.camera_url = self.camera_url.map(|u| mask_url_password(&u));
        self
    }
}

/// Where the password sits in `scheme://user:password@host/…`: the byte range.
fn url_password_range(url: &str) -> Option<std::ops::Range<usize>> {
    let start = url.find("://")? + 3;
    let rest = &url[start..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let at = rest[..auth_end].rfind('@')?;
    let colon = rest[..at].find(':')?;
    Some(start + colon + 1..start + at)
}

/// A camera URL as shown back: its password (`user:password@`) masked.
pub fn mask_url_password(url: &str) -> String {
    match url_password_range(url) {
        Some(r) if !r.is_empty() => format!("{}{SECRET_MASK}{}", &url[..r.start], &url[r.end..]),
        _ => url.to_owned(),
    }
}

/// A camera URL sent back with its password still masked keeps the stored password.
pub fn restore_url_password(new: &str, stored: Option<&str>) -> String {
    let (Some(r), Some(old)) = (url_password_range(new), stored) else {
        return new.to_owned();
    };
    match url_password_range(old) {
        Some(o) if new[r.clone()] == *SECRET_MASK => {
            format!("{}{}{}", &new[..r.start], &old[o], &new[r.end..])
        }
        _ => new.to_owned(),
    }
}

#[cfg(test)]
mod camera_url_tests {
    use super::*;

    #[test]
    fn camera_password_is_masked_and_restored() {
        let u = "http://admin:s3cret@10.0.0.50/cgi-bin/snapshot.cgi?user=x";
        let shown = mask_url_password(u);
        assert_eq!(
            shown,
            "http://admin:••••@10.0.0.50/cgi-bin/snapshot.cgi?user=x"
        );
        assert_eq!(restore_url_password(&shown, Some(u)), u);
        // A new password, or no password, is taken as sent.
        let changed = "http://admin:other@10.0.0.50/snap";
        assert_eq!(restore_url_password(changed, Some(u)), changed);
        assert_eq!(
            mask_url_password("http://10.0.0.50/snap.jpg"),
            "http://10.0.0.50/snap.jpg"
        );
        assert_eq!(
            mask_url_password("http://cam.local/a@b"),
            "http://cam.local/a@b"
        );
    }
}

/// A printer record enriched with active path info (from the driver manager).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterWithStatus {
    #[serde(flatten)]
    pub printer: Printer,
    /// Index of the currently active connection path (0 = primary).
    pub active_path_index: Option<i64>,
    /// Display name of the currently active connection path.
    pub active_path_name: Option<String>,
}

/// Fields required to create a new printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatePrinter {
    pub name: String,
    pub firmware: FirmwareKind,
    pub primary_url: Option<String>,
    pub api_key: Option<String>,
    pub serial_number: Option<String>,
    pub access_code: Option<String>,
    /// PrusaLink Digest user name.
    #[serde(default)]
    #[ts(optional)]
    pub username: Option<String>,
    /// Marlin over TCP settings.
    #[serde(default)]
    #[ts(optional)]
    pub marlin: Option<MarlinSettings>,
    /// Camera snapshot / MJPEG URL set by hand.
    #[serde(default)]
    #[ts(optional)]
    pub camera_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub hardened_nozzle: bool,
    #[serde(default)]
    pub slicer_profiles: Vec<String>,
    pub sort_order: Option<i64>,
    #[serde(default)]
    pub fail_after_checks: Option<i64>,
    #[serde(default)]
    pub return_after_secs: Option<i64>,
}

/// Fields that may be updated on an existing printer.
/// `None` = leave unchanged.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdatePrinter {
    pub name: Option<String>,
    pub firmware: Option<FirmwareKind>,
    pub primary_url: Option<String>,
    pub api_key: Option<String>,
    pub serial_number: Option<String>,
    pub access_code: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub username: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub marlin: Option<MarlinSettings>,
    /// Camera URL set by hand; `""` removes it.
    #[serde(default)]
    #[ts(optional)]
    pub camera_url: Option<String>,
    pub tags: Option<Vec<String>>,
    pub hardened_nozzle: Option<bool>,
    pub slicer_profiles: Option<Vec<String>>,
    pub sort_order: Option<i64>,
    pub fail_after_checks: Option<i64>,
    pub return_after_secs: Option<i64>,
    pub plate_clear: Option<bool>,
    pub auto_start_from_queue: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub usage_reporter: Option<UsageReporter>,
    /// Bambu: the owner ticked (or cleared) "LAN Developer Mode" on the printer.
    #[serde(default)]
    #[ts(optional)]
    pub lan_developer_mode: Option<bool>,
}

// ---------------------------------------------------------------------------
// PrinterPath
// ---------------------------------------------------------------------------

/// A tiered connection path for a printer (ordered by `priority` ascending).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterPath {
    pub id: i64,
    pub printer_id: i64,
    pub name: String,
    pub url: String,
    pub priority: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Fields required to create a new printer path.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatePrinterPath {
    pub printer_id: i64,
    pub name: String,
    pub url: String,
    pub priority: Option<i64>,
}

/// Fields that may be updated on an existing printer path.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdatePrinterPath {
    pub name: Option<String>,
    pub url: Option<String>,
    pub priority: Option<i64>,
}

// ---------------------------------------------------------------------------
// PrinterSsh
// ---------------------------------------------------------------------------

/// SSH / SFTP settings for a printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterSsh {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub printer_id: i64,
    pub ssh_user: String,
    #[ts(type = "number")]
    pub ssh_port: i64,
    /// "key" | "password"
    pub auth_type: String,
    /// SHA-256 fingerprint of the pinned host key (TOFU).
    pub host_key_fingerprint: Option<String>,
    /// A different key the server presented; connections are refused until trusted.
    pub pending_host_key_fingerprint: Option<String>,
    /// A password is stored (never returned).
    pub has_password: bool,
    /// Close idle SSH/SFTP/terminal connections after this many seconds; 0 = never.
    #[ts(type = "number")]
    pub idle_timeout_secs: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Fields for creating or updating SSH settings on a printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpsertPrinterSsh {
    pub ssh_user: String,
    #[ts(type = "number | null")]
    pub ssh_port: Option<i64>,
    /// "key" | "password"
    pub auth_type: Option<String>,
    /// Only used when auth_type = "password"; encrypted at rest. `None` keeps the stored one.
    pub password: Option<String>,
    /// Idle auto-close in seconds (0 = never). `None` keeps the stored value (default 900).
    #[ts(type = "number | null")]
    pub idle_timeout_secs: Option<i64>,
}

// ---------------------------------------------------------------------------
// ShellMacro
// ---------------------------------------------------------------------------

/// A named multi-line shell macro stored in Foreman.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellMacro {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    /// Multi-line command body, newline-separated.
    pub commands: String,
    /// "printer" | "all_ssh"
    pub scope: String,
    /// Null when scope = "all_ssh".
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    pub ask_before_run: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Fields required to create a new shell macro.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateShellMacro {
    pub name: String,
    pub commands: String,
    pub scope: Option<String>,
    pub ask_before_run: Option<bool>,
}

/// Fields that may be updated on an existing shell macro.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateShellMacro {
    pub name: Option<String>,
    pub commands: Option<String>,
    /// "printer" | "all_ssh"
    pub scope: Option<String>,
    pub ask_before_run: Option<bool>,
}

// ---------------------------------------------------------------------------
// Auth
// ---------------------------------------------------------------------------

/// An API key as listed in Settings → Security (the secret itself is never returned).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApiKey {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    /// First characters of the key, for recognising it.
    pub prefix: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
    /// Set for a printer's slicer key: it only uploads, to that printer.
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
}

// ---------------------------------------------------------------------------
// SftpEntry  (returned by SFTP directory list)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SftpEntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// A single entry in an SFTP directory listing.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub kind: SftpEntryKind,
    #[ts(type = "number | null")]
    pub size: Option<u64>,
    /// Unix timestamp (seconds since epoch), if available.
    #[ts(type = "number | null")]
    pub modified: Option<i64>,
}

// ---------------------------------------------------------------------------
// AttentionItem
// ---------------------------------------------------------------------------

/// A live attention item (cleared_at IS NULL in the DB).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AttentionItem {
    pub id: i64,
    pub printer_id: Option<i64>,
    /// Kind tag: "offline" | "error" (auto-raised) + future manual kinds.
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
    /// The job a "print finished" item is about (rate it Good / Failed).
    #[ts(type = "number | null")]
    pub job_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// Only this person sees the item (about their own Bambu account); `None` = everyone.
    #[ts(type = "number | null")]
    pub user_id: Option<i64>,
}

// ---------------------------------------------------------------------------
// Library (task 3.1)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LibraryEntryKind {
    File,
    Folder,
}

/// A file or folder in the Library (path is relative to the library root, `/`-separated).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LibraryEntry {
    #[ts(type = "number")]
    pub id: i64,
    pub path: String,
    pub name: String,
    pub kind: LibraryEntryKind,
    #[ts(type = "number")]
    pub size: i64,
    /// SHA-256 hex of the file contents.
    pub hash: Option<String>,
    pub added_at: String,
    pub starred: bool,
    /// Set while the entry is in the trash.
    pub deleted_at: Option<String>,
    /// `gcode` | `bgcode` | `3mf` | `stl` | `other` (files only).
    pub format: Option<String>,
    /// `/api/library/files/{id}/thumb` when a thumbnail exists.
    pub thumb_url: Option<String>,
    /// Parsed print time (seconds), for grid cards.
    #[ts(type = "number | null")]
    pub print_time_secs: Option<i64>,
    /// Parsed per-tool filament use, for grid cards.
    pub tools: Vec<ToolUsage>,
    /// tool | ams | change (null until parsed).
    pub slot_kind: Option<SlotKind>,
    /// Filaments the file needs (5.2).
    pub slots: Vec<FilamentSlot>,
}

/// Filament use for one tool / extruder / AMS slot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ToolUsage {
    pub index: u32,
    pub material: Option<String>,
    /// `#RRGGBB`.
    pub colour: Option<String>,
    pub grams: Option<f64>,
    pub mm: Option<f64>,
    /// Slicer filament preset (`filament_settings_id`).
    pub preset: Option<String>,
    /// From a preset named like `Vendor Name (#ID) - Spoolman`.
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
}

/// How a file's filaments reach the nozzle (W9 slot model).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum SlotKind {
    /// One slot per physical tool / extruder (single-tool files too).
    #[default]
    Tool,
    /// One extruder fed by an AMS / MMU: one slot per filament (tray).
    Ams,
    /// One extruder, several filaments in sequence (M600 / colour change):
    /// the user swaps spools by hand during the print.
    Change,
}

impl SlotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Ams => "ams",
            Self::Change => "change",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "ams" => Self::Ams,
            "change" => Self::Change,
            _ => Self::Tool,
        }
    }
}

/// One filament a sliced file needs: a tool, an AMS tray, or one colour of a
/// colour-change print. `index` is what project plates map to colour slots.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FilamentSlot {
    /// Tool index (tool / ams) or colour order (change), from 0.
    pub index: u32,
    /// Extruder / filament id (0-based) that prints it.
    pub tool: u32,
    /// "T0", "AMS 2", "Colour 1".
    pub label: String,
    pub material: Option<String>,
    /// `#RRGGBB`.
    pub colour: Option<String>,
    pub grams: Option<f64>,
    pub mm: Option<f64>,
    /// Slicer filament preset.
    pub preset: Option<String>,
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
    /// Bambu `tray_info_idx` (filament preset id, e.g. `GFA00`); the AMS tray
    /// itself is chosen when the print is sent.
    pub tray: Option<String>,
}

/// Slots from per-tool facts, for files parsed before slots existed.
pub fn slots_from_tools(tools: &[ToolUsage]) -> Vec<FilamentSlot> {
    tools
        .iter()
        .filter(|t| t.grams.map(|g| g > 0.0).unwrap_or(true))
        .map(|t| FilamentSlot {
            index: t.index,
            tool: t.index,
            label: format!("T{}", t.index),
            material: t.material.clone(),
            colour: t.colour.clone(),
            grams: t.grams,
            mm: t.mm,
            preset: t.preset.clone(),
            spool_id: t.spool_id,
            tray: None,
        })
        .collect()
}

/// One sliced plate of a 3MF project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlateSummary {
    pub index: u32,
    #[ts(type = "number | null")]
    pub print_time_secs: Option<i64>,
    pub weight_g: Option<f64>,
    pub tools: Vec<ToolUsage>,
}

/// Facts extracted from a print file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileMeta {
    pub format: String,
    /// `ok` | `unsupported` | `error`.
    pub parse_status: String,
    pub parse_error: Option<String>,
    pub slicer: Option<String>,
    pub slicer_version: Option<String>,
    pub printer_model: Option<String>,
    /// Slicer printer profile name (`printer_settings_id`); matched against a printer's slicer profiles.
    pub printer_settings_id: Option<String>,
    /// Bambu printer model code from `slice_info.config` (e.g. `N2S` = A1 mini).
    pub printer_model_id: Option<String>,
    pub nozzle_diameter: Option<f64>,
    /// The bed (build plate) the slice was made for, as the slicer names it
    /// (Bambu 3MF `curr_bed_type`, e.g. `Textured PEI Plate`).
    #[serde(default)]
    pub bed_type: Option<String>,
    #[ts(type = "number | null")]
    pub print_time_secs: Option<i64>,
    pub layer_count: Option<u32>,
    pub bed_width: Option<f64>,
    pub bed_depth: Option<f64>,
    pub filament_settings_id: Option<String>,
    #[ts(type = "number | null")]
    pub suggested_spool_id: Option<i64>,
    pub tools: Vec<ToolUsage>,
    pub plates: Vec<PlateSummary>,
    /// tool | ams | change.
    #[serde(default)]
    pub slot_kind: SlotKind,
    /// The filaments this file needs (see [`FilamentSlot`]).
    #[serde(default)]
    pub slots: Vec<FilamentSlot>,
    /// Extended commands (macros) the file's start and end call, upper case
    /// (`PRINT_START`, `SET_VELOCITY_LIMIT`); checked against a Klipper printer's
    /// macros before Send ([`crate::klipper_macros`]).
    #[serde(default)]
    pub commands: Vec<String>,
    /// `gcode_flavor` from the slicer's settings (`klipper`, `marlin2`, …).
    #[serde(default)]
    pub gcode_flavor: Option<String>,
    /// Sliced by Foreman: the printer, machine preset and nozzle it was made for.
    #[serde(default)]
    pub sliced_for: Option<SlicedFor>,
    /// Where the printed part sits on the bed (plain G-code), as opposed to
    /// `bed_width`/`bed_depth`, which are the bed the slicer profile was made for.
    #[serde(default)]
    pub part: Option<PartBounds>,
}

/// The printed part's extents on the bed, in mm (machine coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PartBounds {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl PartBounds {
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }
    pub fn depth(&self) -> f64 {
        self.max_y - self.min_y
    }
    pub fn center(&self) -> (f64, f64) {
        (
            (self.min_x + self.max_x) / 2.0,
            (self.min_y + self.max_y) / 2.0,
        )
    }
    /// Inside a `w`×`d` bed whose corner is at 0,0 (half a millimetre of slack).
    pub fn fits(&self, w: f64, d: f64) -> bool {
        self.min_x >= -0.5 && self.min_y >= -0.5 && self.max_x <= w + 0.5 && self.max_y <= d + 0.5
    }
}

/// The printer a Foreman slice was made for. Other printers may print it only when
/// they slice with the same machine preset at the same nozzle (`also_fits`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SlicedFor {
    #[ts(type = "number")]
    pub printer_id: i64,
    pub printer_name: String,
    pub machine: String,
    pub nozzle: Option<f64>,
    /// Other printers mapped to the same machine preset and nozzle.
    #[ts(type = "number[]")]
    pub also_fits: Vec<i64>,
    /// Library ids of the parts it was sliced from ("Re-slice for …" opens them).
    #[serde(default)]
    #[ts(type = "number[]")]
    pub sources: Vec<i64>,
    /// Copies of each source part, in the same order.
    #[serde(default)]
    pub copies: Vec<u32>,
    /// The print profile and the settings changed from it, for "Re-slice".
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub overrides: serde_json::Map<String, serde_json::Value>,
    /// A swatch made with one spool is for that spool (Send asks for it by name).
    #[serde(default)]
    pub swatch_spool: Option<SwatchSpool>,
    /// The printer slot each filament (in order) was sliced for; Send prints from
    /// them on that printer.
    #[serde(default)]
    pub slots: Vec<Option<u32>>,
}

/// The spool a swatch was made for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SwatchSpool {
    #[ts(type = "number")]
    pub id: i64,
    /// "#12 PolyLite PLA Grey".
    pub name: String,
}

impl FileMeta {
    /// This file as one plate of a multi-plate 3MF (1-based): that plate's time,
    /// filaments and grams. `None` or an unknown plate leaves the file as it is.
    pub fn for_plate(&self, plate: Option<u32>) -> FileMeta {
        let mut m = self.clone();
        let Some(p) = plate.and_then(|n| self.plates.iter().find(|p| p.index == n)) else {
            return m;
        };
        m.print_time_secs = p.print_time_secs.or(m.print_time_secs);
        if !p.tools.is_empty() {
            m.tools = p.tools.clone();
            m.slots = slots_from_tools(&m.tools);
        }
        m
    }

    /// The file's filament slots (falls back to its tools for old rows).
    pub fn filament_slots(&self) -> Vec<FilamentSlot> {
        if self.slots.is_empty() {
            slots_from_tools(&self.tools)
        } else {
            self.slots.clone()
        }
    }
}

/// `GET /api/library/files/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LibraryFileDetails {
    pub entry: LibraryEntry,
    pub meta: Option<FileMeta>,
}

// ---------------------------------------------------------------------------
// Queues (task 3.5)
// ---------------------------------------------------------------------------

/// Lifecycle of a queue item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum QueueStatus {
    Waiting,
    Sending,
    Printing,
    Done,
    Failed,
    Cancelled,
}

impl QueueStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Sending => "sending",
            Self::Printing => "printing",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "sending" => Self::Sending,
            "printing" => Self::Printing,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Waiting,
        }
    }

    /// Sending or printing: the item occupies its printer.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Sending | Self::Printing)
    }
}

/// Where a queue item came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum QueueSource {
    Manual,
    Slicer,
    Project,
}

impl QueueSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Slicer => "slicer",
            Self::Project => "project",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "slicer" => Self::Slicer,
            "project" => Self::Project,
            _ => Self::Manual,
        }
    }
}

/// One job waiting in (or dispatched from) a printer queue or the fleet queue.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QueueItem {
    #[ts(type = "number")]
    pub id: i64,
    /// Library entry to print.
    #[ts(type = "number")]
    pub file_id: i64,
    /// File name when it was queued (kept if the Library entry goes away).
    pub file_name: String,
    pub source: QueueSource,
    pub added_by: String,
    pub added_at: String,
    pub status: QueueStatus,
    /// Lane: `null` = fleet queue, else that printer's queue. Once a fleet item is
    /// dispatched this is the printer it went to and `from_fleet` is true.
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    pub from_fleet: bool,
    /// Order inside the lane (lower first).
    #[ts(type = "number")]
    pub position: i64,
    /// Why it failed (upload / start error, missing file).
    pub error: Option<String>,
    pub updated_at: String,
    /// The project plate this print belongs to (W9), if any.
    #[ts(type = "number | null")]
    pub project_plate_id: Option<i64>,
    /// Plate of a multi-plate file to print (1-based); null = plate 1.
    #[ts(type = "number | null")]
    pub plate: Option<u32>,
}

// ---------------------------------------------------------------------------
// Jobs (task 3.6)
// ---------------------------------------------------------------------------

/// Who reports a printer's filament use to Spoolman.
/// `auto` = Moonraker when its `[spoolman]` link is connected, else Foreman.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum UsageReporter {
    #[default]
    Auto,
    Moonraker,
    Foreman,
}

impl UsageReporter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Moonraker => "moonraker",
            Self::Foreman => "foreman",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "moonraker" => Self::Moonraker,
            "foreman" => Self::Foreman,
            _ => Self::Auto,
        }
    }
}

/// How a job ended, as the printer reported it. `running` while it prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum JobEnd {
    Running,
    Complete,
    Cancelled,
    Error,
}

impl JobEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Complete => "complete",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "complete" => Self::Complete,
            "cancelled" => Self::Cancelled,
            "error" => Self::Error,
            _ => Self::Running,
        }
    }
}

/// The user's verdict on a job. A clean finish starts unrated (`None` on the job)
/// until someone rates it from Attention or History; a cancel starts `cancelled`
/// and an error starts `failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    Good,
    Failed,
    Cancelled,
}

impl JobOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "good" => Some(Self::Good),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// What kind of failure a failed job was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FailCategory {
    Adhesion,
    Warping,
    Spaghetti,
    LayerShift,
    /// Clog or under-extrusion.
    UnderExtrusion,
    /// Filament runout or tangle.
    Filament,
    /// Power or connection loss.
    PowerConnection,
    UserCancel,
    Other,
}

impl FailCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Adhesion => "adhesion",
            Self::Warping => "warping",
            Self::Spaghetti => "spaghetti",
            Self::LayerShift => "layer_shift",
            Self::UnderExtrusion => "under_extrusion",
            Self::Filament => "filament",
            Self::PowerConnection => "power_connection",
            Self::UserCancel => "user_cancel",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Adhesion,
            Self::Warping,
            Self::Spaghetti,
            Self::LayerShift,
            Self::UnderExtrusion,
            Self::Filament,
            Self::PowerConnection,
            Self::UserCancel,
            Self::Other,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
    }

    /// The category a free-text reason names; `None` for an empty one. Migration
    /// 0030 maps old reasons the same way, in the same order.
    pub fn classify(reason: &str) -> Option<Self> {
        let r = reason.trim().to_ascii_lowercase();
        if r.is_empty() {
            return None;
        }
        const WORDS: &[(FailCategory, &[&str])] = &[
            (FailCategory::Spaghetti, &["spaghetti"]),
            (
                FailCategory::LayerShift,
                &["layer shift", "layershift", "shifted"],
            ),
            (
                FailCategory::UnderExtrusion,
                &["clog", "under-extru", "underextru", "under extru", "jam"],
            ),
            (
                FailCategory::Filament,
                &["runout", "run out", "ran out", "tangle"],
            ),
            (
                FailCategory::PowerConnection,
                &["power", "connection", "disconnect", "offline", "network"],
            ),
            (FailCategory::UserCancel, &["cancel", "abort"]),
            (FailCategory::Warping, &["warp", "curl"]),
            (
                FailCategory::Adhesion,
                &["adhesion", "detach", "came off", "first layer"],
            ),
        ];
        Some(
            WORDS
                .iter()
                .find(|(_, words)| words.iter().any(|w| r.contains(w)))
                .map_or(Self::Other, |(c, _)| *c),
        )
    }

    /// The text is only a category's name (an old reason button, or the key), so it
    /// says nothing the category doesn't.
    pub fn is_bare_name(reason: &str) -> bool {
        const NAMES: &[&str] = &[
            "adhesion",
            "warping",
            "spaghetti",
            "layer shift",
            "layer_shift",
            "clog",
            "under_extrusion",
            "filament",
            "power_connection",
            "user_cancel",
            "other",
        ];
        NAMES.contains(&reason.trim().to_ascii_lowercase().as_str())
    }
}

/// Filament for one tool of a job: planned (from the file) and deducted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JobTool {
    pub index: u32,
    pub material: Option<String>,
    pub colour: Option<String>,
    /// Grams the file needs for a full print.
    pub grams_planned: Option<f64>,
    /// Grams this print used: planned for a full print, planned × progress for a
    /// cancelled / failed one. Set when the job ends.
    pub grams_used: Option<f64>,
    /// Grams Foreman took off the spool (0 when Moonraker reports, or no spool).
    pub grams_deducted: f64,
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
    /// Bambu: the AMS slot (`ams_id * 4 + tray`, 254 = external) this filament was sent to,
    /// as in the `ams_mapping` the start command carried. Deduction follows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub slot: Option<u32>,
    /// The printer host's own estimate for this tool, mm (OctoPrint `/api/job`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mm_estimate: Option<f64>,
}

/// One print: started, ended, what it used and how it went.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Job {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// Printer name when the job ran (kept if the printer is deleted).
    pub printer_name: String,
    /// Library file, when Foreman sent it.
    #[ts(type = "number | null")]
    pub file_id: Option<i64>,
    pub file_name: String,
    #[ts(type = "number | null")]
    pub queue_item_id: Option<i64>,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// Seconds from start to end (printer-reported print time when known).
    #[ts(type = "number | null")]
    pub duration_secs: Option<i64>,
    pub end: JobEnd,
    pub outcome: Option<JobOutcome>,
    /// Free-text note on a failed job.
    pub fail_reason: Option<String>,
    /// The kind of failure; None when not given (or not a failure).
    pub fail_category: Option<FailCategory>,
    pub error: Option<String>,
    /// Who reported filament use for this job: `moonraker` or `foreman`.
    pub usage_reporter: String,
    pub grams_planned: Option<f64>,
    /// Sum of the tools' `grams_used`.
    pub grams_used: Option<f64>,
    /// Grams Foreman took off spools (0 when Moonraker reports usage itself).
    pub grams_deducted: f64,
    /// Main material (first tool).
    pub material: Option<String>,
    pub tools: Vec<JobTool>,
    /// `/api/library/files/{id}/thumb` when the file has one.
    pub thumb_url: Option<String>,
    /// The filament this print is a swatch of; `None` for every other print.
    #[ts(type = "number | null")]
    pub swatch_filament_id: Option<i64>,
    /// `filament.usage` when the job started (doc 11): `host_live`,
    /// `foreman_progress`, …; None on jobs from before it was recorded.
    pub usage_source: Option<String>,
    /// The last progress (0–1) the printer confirmed for this job.
    pub progress_confirmed: Option<f64>,
    /// Whether the end is confirmed: `finished` | `failed` | `unknown`
    /// (e.g. the connection was lost). None while running.
    pub outcome_confirmed: Option<OutcomeConfirmed>,
}

/// How sure Foreman is of how a job ended (doc 11): the filament engine turns an
/// unknown end into an uncertainty range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeConfirmed {
    /// The printer reported a finished print.
    Finished,
    /// The printer reported a cancel or an error.
    Failed,
    /// No end report (connection lost, the host went away).
    Unknown,
}

impl OutcomeConfirmed {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "finished" => Some(Self::Finished),
            "failed" => Some(Self::Failed),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// `PATCH /api/jobs/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JobOutcomeUpdate {
    pub outcome: JobOutcome,
    #[serde(default)]
    pub fail_reason: Option<String>,
    /// Left out: taken from `fail_reason` when that names one.
    #[serde(default)]
    pub fail_category: Option<FailCategory>,
}

/// `GET /api/jobs` result.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JobList {
    pub jobs: Vec<Job>,
    #[ts(type = "number")]
    pub total: i64,
}

/// Per printer, over the stats period.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterStats {
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    pub name: String,
    pub hours: f64,
    #[ts(type = "number")]
    pub jobs: i64,
    #[ts(type = "number")]
    pub good: i64,
    #[ts(type = "number")]
    pub failed: i64,
    #[ts(type = "number")]
    pub cancelled: i64,
    /// failed / (jobs − cancelled − still running); 0 when none.
    pub failure_rate: f64,
    /// Share of the period spent printing, 0–100.
    pub utilization_pct: f64,
}

/// Grams by material or by spool.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UsageStat {
    pub key: String,
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
    pub grams: f64,
    #[ts(type = "number")]
    pub jobs: i64,
}

/// `GET /api/jobs/stats`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct JobStats {
    pub from: String,
    pub to: String,
    pub hours: f64,
    #[ts(type = "number")]
    pub jobs: i64,
    #[ts(type = "number")]
    pub good: i64,
    #[ts(type = "number")]
    pub failed: i64,
    #[ts(type = "number")]
    pub cancelled: i64,
    #[ts(type = "number")]
    pub unrated: i64,
    /// 1 − failed / (jobs − cancelled − running); null when there are none.
    pub success_rate: Option<f64>,
    pub grams: f64,
    pub printers: Vec<PrinterStats>,
    pub by_material: Vec<UsageStat>,
    pub by_spool: Vec<UsageStat>,
    /// Failed jobs per printer and category, most first.
    pub fail_reasons: Vec<FailReasonStat>,
    /// Per printer and day (UTC), for the failure rate over time.
    pub fail_days: Vec<FailDayStat>,
    pub fails_by_material: Vec<FailUsageStat>,
    pub fails_by_spool: Vec<FailUsageStat>,
}

/// Failed jobs of one category on one printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FailReasonStat {
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// None: the job was marked failed without one.
    pub category: Option<FailCategory>,
    #[ts(type = "number")]
    pub count: i64,
}

/// One printer's jobs started on one day.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FailDayStat {
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// `YYYY-MM-DD`, UTC.
    pub date: String,
    #[ts(type = "number")]
    pub failed: i64,
    /// Jobs the rate counts: not cancelled, not still running.
    #[ts(type = "number")]
    pub jobs: i64,
}

/// Failures of the jobs that used a material, or a spool.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FailUsageStat {
    pub key: String,
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
    #[ts(type = "number")]
    pub failed: i64,
    /// As [`FailDayStat::jobs`].
    #[ts(type = "number")]
    pub jobs: i64,
}
