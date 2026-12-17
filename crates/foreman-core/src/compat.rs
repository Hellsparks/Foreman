//! Compatibility engine (task 3.3).
//!
//! One function that takes file facts + printer capabilities + printer state +
//! loaded spools (AMS trays) and returns a per-printer verdict.
//!
//! Used by Send, fleet queue, and (future) MCP.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    domain::{FileMeta, FirmwareKind, Printer, ToolUsage},
    driver::PrinterCapabilities,
    drivers::bambu_control::{match_slots, EXTERNAL_SLOT},
    events::{AmsTray, PrinterState, PrinterStatus},
    filament::{self, LoadedSlot, SpoolFacts},
    tracking::FilamentMode,
};

// ---------------------------------------------------------------------------
// Verdict
// ---------------------------------------------------------------------------

/// Compatibility verdict for one printer × one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Printer is idle, compatible, has matching filament.
    Ready,
    /// Printer is busy (printing/paused) but otherwise compatible.
    Busy,
    /// Printer needs its plate cleared first.
    Plate,
    /// Material type mismatch (e.g. file wants PETG, printer has PLA loaded).
    Material,
    /// No spool / AMS tray detected for the needed material.
    NoSpool,
    /// The loaded spool can't hold what the file needs, even at the top of its range.
    NotEnough,
    /// File exceeds the printer's bed dimensions.
    TooBig,
    /// Nozzle mismatch (e.g. file needs hardened nozzle for abrasive material).
    Nozzle,
    /// Printer is offline / unreachable.
    Offline,
    /// Foreman can't start or control prints on this printer (Bambu in cloud mode).
    Unsupported,
    /// Foreman reaches this printer only over Bambu Cloud: it can be watched, not sent to.
    CloudOnly,
    /// The file was made for another printer (or a Bambu one): slice it again for this one.
    Gcode,
    /// Made for this printer, but its start/end G-code calls a macro the printer
    /// lacks (`PRINT_START` on a printer with `START_PRINT`).
    Macros,
}

/// What Send may offer for one printer, decided from its verdict alone
/// ([`Verdict::actions`]). Send, the queue and the UI all read this.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendActions {
    /// "Print now" can start it on this printer.
    pub print_now: bool,
    /// "Print now" only after the user confirms the plate is clear.
    pub needs_plate_confirm: bool,
    /// The file can wait in this printer's queue.
    pub queue: bool,
}

impl Verdict {
    /// The one place that maps a verdict to the actions Send offers.
    pub fn actions(&self) -> SendActions {
        let print_now = matches!(self, Verdict::Ready | Verdict::Plate);
        SendActions {
            print_now,
            needs_plate_confirm: *self == Verdict::Plate,
            // A file that can never print here (too big, wrong nozzle) doesn't
            // wait in its queue either, and a watch-only printer (cloud mode,
            // cloud only) never takes a queued job.
            queue: !matches!(
                self,
                Verdict::TooBig
                    | Verdict::Nozzle
                    | Verdict::Unsupported
                    | Verdict::CloudOnly
                    | Verdict::Gcode
                    | Verdict::Macros
            ),
        }
    }

    /// The one place that maps a verdict to where Send lists the printer.
    pub fn group(&self) -> SendGroup {
        match self {
            Verdict::Ready | Verdict::Plate | Verdict::Busy => SendGroup::Now,
            // Offline: queue it now, it starts when the printer is back.
            Verdict::Material | Verdict::NoSpool | Verdict::NotEnough | Verdict::Offline => {
                SendGroup::Fix
            }
            Verdict::TooBig
            | Verdict::Nozzle
            | Verdict::Unsupported
            | Verdict::CloudOnly
            | Verdict::Gcode
            | Verdict::Macros => SendGroup::Cannot,
        }
    }
}

/// Where Send lists a printer for one file, decided from its verdict alone
/// ([`Verdict::group`]). Buttons still come from [`Verdict::actions`]; the
/// `cannot` group shows its reason only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SendGroup {
    /// Can print now, or wait in this printer's queue while it is busy.
    Now,
    /// Needs something first: a spool loaded or swapped, or the printer back online.
    Fix,
    /// Can't print this file from here: too big, wrong nozzle, watch-only.
    #[default]
    Cannot,
}

/// Reason shown wherever a cloud-mode printer's print controls are refused.
pub const CLOUD_MODE: &str = "Not supported (cloud mode)";

/// Reason shown for an offline printer that could take the file (Send's
/// "Needs something first" group, next to its Queue button).
pub const OFFLINE: &str = "Offline: a queued job waits until it's back";

/// Reason shown when the printer's only live path is Bambu Cloud (monitoring only).
pub const CLOUD_ONLY: &str = "Cloud only: watch, can't send";

/// How Foreman reaches a printer right now: the kind of its active connection path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// A LAN / VPN path (or no path information: the printer's own address).
    #[default]
    Lan,
    /// Bambu Cloud MQTT: status only, no upload, start or commands.
    Cloud,
}

impl Reach {
    /// What can be done over this kind of path.
    pub fn can_send(self) -> bool {
        self == Reach::Lan
    }
}

/// Why Foreman can't send, start, pause, resume or cancel prints on `p`, if it can't,
/// with the verdict that says so. The one place that decides it: compat, Send, the
/// queue, Start next, printer commands and the UI flags all ask here.
pub fn control_refusal(p: &Printer, reach: Reach) -> Option<(Verdict, &'static str)> {
    if !reach.can_send() {
        return Some((Verdict::CloudOnly, CLOUD_ONLY));
    }
    // Bambu over LAN: control only when proven (docs/12): firmware below the series'
    // authorization cutoff, or the owner ticked LAN Developer Mode. Else watch-only.
    if p.firmware != FirmwareKind::Bambu {
        return None;
    }
    crate::drivers::bambu_control::lan_control(
        p.serial_number.as_deref(),
        p.bambu_firmware.as_deref(),
        p.lan_developer_mode,
    )
    .err()
    .map(|reason| (Verdict::Unsupported, reason))
}

/// What the UI may offer on one printer, from its driver and active connection
/// path ([`printer_features`]). The printer page renders from this, never from
/// the driver name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterFeatures {
    /// Only status can be shown: temps, state, progress, AMS. No controls.
    pub watch_only: bool,
    /// G-code console.
    pub console: bool,
    /// Named macros.
    pub macros: bool,
    /// XY/Z jog and homing.
    pub jog: bool,
    /// Z babystep (ΔZ).
    pub z_babystep: bool,
    /// Motors off.
    pub motors_off: bool,
    /// Extrude / retract.
    pub extruder: bool,
    /// Set nozzle / bed targets.
    pub set_temps: bool,
    /// Pause / resume / cancel the running print.
    pub print_control: bool,
    /// A camera Foreman can show (`/api/printers/{id}/snapshot` answers).
    pub webcam: bool,
    /// Printer files over SFTP (Files tab).
    pub files: bool,
    /// SSH terminal (Terminal tab).
    pub terminal: bool,
    /// Files can be sent and started here.
    pub send: bool,
    /// The printer's own web UI (Mainsail / Fluidd) can be opened in a Foreman
    /// window; `PrinterWithStatus.native_ui` says which and where.
    pub native_ui: bool,
    /// Print speed presets 1-4 (silent … ludicrous).
    #[serde(default)]
    pub speed_levels: bool,
    /// Named fans (part, aux, chamber) with a percentage.
    #[serde(default)]
    pub fans: bool,
    /// The console sends G-code but the printer never answers with text (Bambu).
    #[serde(default)]
    pub console_send_only: bool,
}

/// A Klipper printer's own web UI, for "Open Mainsail" / "Open Fluidd".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NativeUi {
    /// "Mainsail", "Fluidd" or "OctoPrint" (from the page title).
    pub kind: String,
    /// Where the web UI answers, e.g. `http://10.0.0.11/`.
    pub url: String,
    /// The page may be shown inside another page. OctoPrint refuses by default
    /// (`X-Frame-Options: sameorigin`): it then opens as its own window / tab.
    #[serde(default = "yes")]
    pub frameable: bool,
}

fn yes() -> bool {
    true
}

/// Moonraker's own port: it serves the API only, never the web UI.
const MOONRAKER_PORT: u16 = 7125;

/// Where a printer's web UI should be, from the URL Foreman connects to it with:
/// same scheme and host, root path; Moonraker's own port (7125) maps to the web
/// port (80), any other port is kept (nginx serving both on 80, or a custom port).
/// OctoPrint and PrusaLink serve their UI and API on one address: the connection URL itself
/// (path prefix kept). None for anything else, or over cloud (Bambu has no web UI).
pub fn native_ui_candidate(
    firmware: &FirmwareKind,
    conn_url: &str,
    reach: Reach,
) -> Option<String> {
    if !reach.can_send() {
        return None;
    }
    if matches!(firmware, FirmwareKind::Octoprint | FirmwareKind::Prusalink) {
        let raw = conn_url.trim();
        let with_scheme = if raw.contains("://") {
            raw.to_owned()
        } else {
            format!("http://{raw}")
        };
        let mut u = url::Url::parse(&with_scheme).ok()?;
        if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
            return None;
        }
        let path = format!("{}/", u.path().trim_end_matches('/'));
        u.set_path(&path);
        u.set_query(None);
        u.set_fragment(None);
        return Some(u.to_string());
    }
    if *firmware != FirmwareKind::Moonraker {
        return None;
    }
    let raw = conn_url.trim();
    if raw.is_empty() {
        return None;
    }
    let with_scheme = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("http://{raw}")
    };
    let mut u = url::Url::parse(&with_scheme).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    if u.port() == Some(MOONRAKER_PORT) {
        u.set_port(None).ok()?;
    }
    u.set_path("/");
    u.set_query(None);
    u.set_fragment(None);
    Some(u.to_string())
}

/// A web page's text. Prusa firmware serves its UI gzipped whether or not the
/// client asked (`Content-Encoding: gzip` always): such a body is inflated, as far
/// as it goes (a page cut short still yields its head).
pub fn page_text(body: &[u8]) -> String {
    if !body.starts_with(&[0x1f, 0x8b]) {
        return String::from_utf8_lossy(body).into_owned();
    }
    use std::io::Read as _;
    let mut d = flate2::read::GzDecoder::new(body);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    while let Ok(n) = d.read(&mut buf) {
        if n == 0 || out.len() > 512 << 10 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// "Mainsail" / "Fluidd" / "OctoPrint" / "PrusaLink" when `html` is that web UI's
/// index page (by its title).
pub fn web_ui_kind(html: &str) -> Option<&'static str> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open_end = lower[start..].find('>')? + start + 1;
    let close = lower[open_end..].find("</title>")? + open_end;
    let title = &lower[open_end..close];
    if title.contains("mainsail") {
        Some("Mainsail")
    } else if title.contains("fluidd") {
        Some("Fluidd")
    } else if title.contains("octoprint") {
        Some("OctoPrint")
    } else if title.contains("prusalink") || title.contains("prusa link") {
        Some("PrusaLink")
    } else {
        None
    }
}

/// The one place that decides [`PrinterFeatures`]. `has_webcam`: the driver
/// reported a camera with a snapshot URL. `has_native_ui`: a Mainsail/Fluidd page
/// answered at [`native_ui_candidate`].
pub fn printer_features(
    p: &Printer,
    reach: Reach,
    has_webcam: bool,
    has_native_ui: bool,
) -> PrinterFeatures {
    let refused = control_refusal(p, reach).is_some();
    let lan = reach.can_send();
    // Commands go through the driver; the server refuses them all while
    // `control_refusal` says so (Bambu over LAN, anything over cloud).
    let cmds = !refused;
    let klipper = p.firmware == FirmwareKind::Moonraker;
    let octoprint = p.firmware == FirmwareKind::Octoprint;
    let prusalink = p.firmware == FirmwareKind::Prusalink;
    let bambu = p.firmware == FirmwareKind::Bambu;
    // PrusaLink's API starts, pauses, resumes and cancels prints, nothing more:
    // no G-code, jog, motors, extruder or temperatures. Paired with Foreman Connect
    // (Foreman is the printer's Connect server) it takes G-code: all of those.
    let machine = cmds && (!prusalink || p.connect_linked);
    // Files / Terminal tabs are SFTP / SSH on the printer host: not something
    // OctoPrint's or PrusaLink's API offers (their files go through Library and Send),
    // and a Marlin board over TCP has no host at all (its SD card, when it has one,
    // is a Library location).
    let ssh = lan
        && !matches!(
            p.firmware,
            FirmwareKind::Bambu
                | FirmwareKind::Octoprint
                | FirmwareKind::Prusalink
                | FirmwareKind::MarlinTcp
        );
    PrinterFeatures {
        watch_only: refused,
        console: machine,
        macros: cmds && klipper,
        jog: machine,
        z_babystep: cmds && klipper,
        motors_off: machine,
        extruder: machine,
        set_temps: machine,
        print_control: cmds,
        // A camera set by hand counts wherever Foreman runs (it fetches the picture).
        // Otherwise: Bambu Cloud carries no camera; on LAN only a camera the driver
        // reported with a snapshot URL counts; a Marlin board has none of its own.
        webcam: p.camera_url.is_some()
            || (lan && has_webcam && p.firmware != FirmwareKind::MarlinTcp),
        files: ssh,
        terminal: ssh,
        send: !refused,
        // Klipper's / OctoPrint's / PrusaLink's web UI over LAN only, and only where
        // one answered.
        native_ui: (klipper || octoprint || prusalink) && lan && has_native_ui,
        speed_levels: cmds && bambu,
        fans: cmds && bambu,
        console_send_only: machine && bambu,
    }
}

/// The reason alone (see [`control_refusal`]).
pub fn control_unsupported(p: &Printer, reach: Reach) -> Option<&'static str> {
    control_refusal(p, reach).map(|(_, r)| r)
}

/// How well what is loaded matches the file's filament, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FilamentMatch {
    /// The loaded spool is the one the file's preset names (`(#ID)`).
    Exact,
    /// Loaded spool / tray matches material and colour.
    Colour,
    /// Loaded spool / tray matches material, colour differs or unknown.
    Material,
    /// Nothing loaded is known; the file's `(#ID)` preset is the only hint.
    Guess,
    /// No filament information (printer doesn't report, file has no material).
    Unknown,
    /// Loaded material doesn't match.
    Mismatch,
    /// Printer tracks spools and nothing is loaded.
    Empty,
}

/// Full compatibility result for one printer.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CompatResult {
    pub printer_id: i64,
    pub printer_name: String,
    pub verdict: Verdict,
    /// Human-readable reason, e.g. "idle · PLA loaded" or "offline".
    pub reason: String,
    /// Optional quick-fix action, e.g. "Plate cleared" or "Load matching spool".
    pub quick_fix: Option<String>,
    /// Filament match level (independent of the verdict's other checks).
    pub filament: FilamentMatch,
    /// What Send may offer here: always `verdict.actions()`.
    #[serde(default)]
    pub actions: SendActions,
    /// Where Send lists this printer: always `verdict.group()`.
    #[serde(default)]
    pub group: SendGroup,
    /// A slot the file would print from is known only by what the printer says is in
    /// it (Bambu AMS): no spool is assigned there.
    #[serde(default)]
    pub unconfirmed: bool,
    /// The only thing in the way is spool assignment (no spool, or not a match): with
    /// spools left out it would be Ready. Send may then offer "Print without a spool"
    /// (`without_spool` on `POST /api/send`): untracked, nothing deducted.
    #[serde(default)]
    pub without_spool: bool,
}

/// What one tool of a file would print from.
#[derive(Default, Clone, Copy)]
struct Feed<'a> {
    spool: Option<&'a SpoolFacts>,
    tray: Option<&'a AmsTray>,
}

// ---------------------------------------------------------------------------
// Input snapshot (everything the engine needs, collected by the caller)
// ---------------------------------------------------------------------------

/// Everything the compatibility check needs for one printer.
#[derive(Clone)]
pub struct PrinterSnapshot {
    pub printer: Printer,
    pub caps: Option<PrinterCapabilities>,
    pub status: Option<PrinterStatus>,
    /// Loaded spools per tool / slot (Klipper: Moonraker's active spool).
    pub loaded: Vec<LoadedSlot>,
    /// Filament tracking mode; decides which verdicts exist.
    pub mode: FilamentMode,
    /// Kind of the printer's active connection path; decides what can be sent.
    pub reach: Reach,
}

impl PrinterSnapshot {
    /// What the engine may look at in this mode: without spool tracking it sees
    /// no loaded spools and no AMS trays, so only file facts and printer state
    /// decide.
    fn for_mode(&self) -> std::borrow::Cow<'_, PrinterSnapshot> {
        if self.mode.tracks_spools() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut status = self.status.clone();
        if let Some(s) = status.as_mut() {
            s.ams_trays.clear();
        }
        std::borrow::Cow::Owned(PrinterSnapshot {
            printer: self.printer.clone(),
            caps: self.caps.clone(),
            status,
            loaded: vec![],
            mode: self.mode,
            reach: self.reach,
        })
    }

    /// The printer tracks a loaded spool (Moonraker with a `[spoolman]` link).
    fn tracks_spools(&self) -> bool {
        self.loaded.iter().any(|s| s.writable)
    }

    /// Spool loaded for a file tool: same tool index, else tool 0 on a
    /// single-tool printer.
    pub fn spool_for(&self, tool: u32) -> Option<&SpoolFacts> {
        let with: Vec<&LoadedSlot> = self.loaded.iter().filter(|s| s.spool.is_some()).collect();
        with.iter()
            .find(|s| s.tool == tool)
            .or_else(|| if with.len() == 1 { with.first() } else { None })
            .and_then(|s| s.spool.as_ref())
    }

    /// The AMS trays (only a Bambu reports any).
    fn trays(&self) -> &[AmsTray] {
        self.status.as_ref().map_or(&[], |s| &s.ams_trays)
    }

    /// What each tool of `file` would print from, by tool index. On a Bambu the file's
    /// tool numbers are not AMS slots: the slot is the one Send would pick.
    fn feeds(&self, file: &FileMeta) -> HashMap<u32, Feed<'_>> {
        let trays = self.trays();
        if trays.is_empty() {
            return file
                .tools
                .iter()
                .map(|t| {
                    let feed = Feed {
                        spool: self.spool_for(t.index),
                        tray: None,
                    };
                    (t.index, feed)
                })
                .collect();
        }
        // No AMS: the external holder feeds everything.
        let external = trays.iter().all(|t| t.slot == EXTERNAL_SLOT);
        let slots: Vec<(u32, u32)> = if external {
            file.tools
                .iter()
                .map(|t| (t.index, EXTERNAL_SLOT))
                .collect()
        } else {
            // All together so tools spread over the slots; if one can't be fed, the
            // others still get theirs.
            let pinned = pinned_slots(file, &self.loaded);
            match_slots(&file.tools, trays, &pinned).unwrap_or_else(|_| {
                file.tools
                    .iter()
                    .filter_map(|t| match_slots(std::slice::from_ref(t), trays, &pinned).ok())
                    .flatten()
                    .collect()
            })
        };
        slots
            .into_iter()
            .map(|(tool, slot)| {
                let feed = Feed {
                    spool: self
                        .loaded
                        .iter()
                        .find(|s| s.tool == slot)
                        .and_then(|s| s.spool.as_ref()),
                    tray: trays.iter().find(|t| t.slot == slot),
                };
                (tool, feed)
            })
            .collect()
    }
}

/// Match one file tool against a tray known only by what the printer says.
fn tray_match(t: &ToolUsage, tray: &AmsTray) -> FilamentMatch {
    let Some(want) = t.material.as_deref() else {
        return FilamentMatch::Unknown;
    };
    if !filament::materials_match(want, tray.material.as_deref().unwrap_or("")) {
        return FilamentMatch::Mismatch;
    }
    let colour_ok = match (t.colour.as_deref(), tray.color.as_deref()) {
        (Some(w), Some(c)) => {
            filament::hex_distance(w, c).is_some_and(|d| d <= filament::COLOUR_MATCH_DISTANCE)
        }
        _ => false,
    };
    if colour_ok {
        FilamentMatch::Colour
    } else {
        FilamentMatch::Material
    }
}

/// Match one file tool against a loaded spool.
fn spool_match(t: &ToolUsage, sp: &SpoolFacts) -> FilamentMatch {
    if t.spool_id.is_some() && t.spool_id == Some(sp.id) {
        return FilamentMatch::Exact;
    }
    let Some(want) = t.material.as_deref() else {
        return FilamentMatch::Unknown;
    };
    let have = sp.material.as_deref().unwrap_or("");
    if !filament::materials_match(want, have) {
        return FilamentMatch::Mismatch;
    }
    let colour_ok = t.colour.as_deref().is_some_and(|c| {
        sp.colours()
            .iter()
            .filter_map(|h| filament::hex_distance(h, c))
            .any(|d| d <= filament::COLOUR_MATCH_DISTANCE)
    });
    if colour_ok {
        FilamentMatch::Colour
    } else {
        FilamentMatch::Material
    }
}

/// Worst match across the file's tools (one mismatching tool spoils it).
fn worst(ms: impl Iterator<Item = FilamentMatch>) -> Option<FilamentMatch> {
    ms.max_by_key(|m| match m {
        FilamentMatch::Exact => 0,
        FilamentMatch::Colour => 1,
        FilamentMatch::Material => 2,
        FilamentMatch::Guess => 3,
        FilamentMatch::Unknown => 4,
        FilamentMatch::Mismatch => 5,
        FilamentMatch::Empty => 6,
    })
}

/// Filament match for a file on a printer, plus a short "what's loaded" note.
fn filament_check(file: &FileMeta, snap: &PrinterSnapshot) -> (FilamentMatch, Option<String>) {
    // Without spool tracking there is nothing to match, and the preset's spool
    // hint means nothing either.
    if !snap.mode.tracks_spools() {
        return (FilamentMatch::Unknown, None);
    }
    let tools: Vec<&ToolUsage> = file.tools.iter().filter(|t| t.material.is_some()).collect();
    let has_guess =
        file.tools.iter().any(|t| t.spool_id.is_some()) || file.suggested_spool_id.is_some();
    // Bambu: tool by tool, whatever sits in the slot it would print from.
    if !snap.trays().is_empty() {
        if tools.is_empty() {
            return (FilamentMatch::Unknown, None);
        }
        let feeds = snap.feeds(file);
        let m = worst(tools.iter().map(|t| match feeds.get(&t.index) {
            Some(Feed {
                spool: Some(sp), ..
            }) => spool_match(t, sp),
            Some(Feed {
                tray: Some(tray), ..
            }) => tray_match(t, tray),
            _ => FilamentMatch::Mismatch,
        }))
        .unwrap_or(FilamentMatch::Unknown);
        let note = tools
            .iter()
            .find_map(|t| feeds.get(&t.index).and_then(|f| f.spool))
            .map(|sp| format!("{} {} loaded", sp.label(), sp.material_label()));
        return (m, note);
    }

    // Loaded spools (Klipper active spool) win over everything else.
    if snap.loaded.iter().any(|s| s.spool.is_some()) {
        let first = snap.loaded.iter().find_map(|s| s.spool.as_ref());
        let note = first.map(|sp| format!("{} {} loaded", sp.label(), sp.material_label()));
        if tools.is_empty() {
            return (FilamentMatch::Unknown, note);
        }
        let m = worst(tools.iter().map(|t| match snap.spool_for(t.index) {
            Some(sp) => spool_match(t, sp),
            None => FilamentMatch::Empty,
        }))
        .unwrap_or(FilamentMatch::Unknown);
        return (m, note);
    }
    if snap.tracks_spools() && !tools.is_empty() {
        return (FilamentMatch::Empty, None);
    }
    if has_guess {
        return (FilamentMatch::Guess, None);
    }
    (FilamentMatch::Unknown, None)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

/// Check one file against one printer. The result's verdict is always one the
/// snapshot's mode allows ([`FilamentMode::allows`]).
pub fn check(file: &FileMeta, snap: &PrinterSnapshot) -> CompatResult {
    let view = snap.for_mode();
    let mut r = check_view(file, &view);
    r.unconfirmed = !view.trays().is_empty() && {
        let feeds = view.feeds(file);
        file.tools.iter().any(|t| {
            feeds
                .get(&t.index)
                .is_some_and(|f| f.spool.is_none() && f.tray.is_some())
        })
    };
    r.actions = r.verdict.actions();
    r.group = r.verdict.group();
    r.without_spool = without_spool_ok(file, snap, &r.verdict);
    debug_assert!(
        snap.mode.allows(&r.verdict),
        "{:?} in {:?}",
        r.verdict,
        snap.mode
    );
    r
}

fn check_view(file: &FileMeta, snap: &PrinterSnapshot) -> CompatResult {
    let p = &snap.printer;
    let name = p.name.clone();
    let id = p.id;

    // 1. Offline: no status or state == Offline.
    let state = snap
        .status
        .as_ref()
        .map(|s| &s.state)
        .unwrap_or(&PrinterState::Offline);
    let (fil, loaded_note) = filament_check(file, snap);
    if let Some((verdict, reason)) = control_refusal(p, snap.reach) {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict,
            reason: reason.into(),
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }
    // A file a Bambu can never print: not a sliced 3MF, or sliced for another model.
    // (Another nozzle is the generic nozzle check below.)
    if p.firmware == FirmwareKind::Bambu {
        if let Some(reason) =
            crate::drivers::bambu_control::file_refusal(file, p.serial_number.as_deref())
        {
            return CompatResult {
                printer_id: id,
                printer_name: name,
                verdict: Verdict::Unsupported,
                reason,
                quick_fix: None,
                filament: fil,
                actions: SendActions::default(),
                group: SendGroup::Cannot,
                unconfirmed: false,
                without_spool: false,
            };
        }
    }
    // G-code made for another printer, or calling macros this one lacks: never
    // printed or queued here, online or not.
    if let Some((verdict, reason)) = gcode_refusal(file, snap) {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict,
            reason,
            quick_fix: Some(format!("Re-slice for {}", p.name)),
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }
    if *state == PrinterState::Offline {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::Offline,
            reason: OFFLINE.into(),
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 2. Bed size check: where the part really is when the file says, else the
    //    bed the slicer profile was made for.
    let too_big = match (file.part, snap.caps.as_ref().and_then(|c| c.bed_size)) {
        (Some(part), Some((bw, bd))) => (!part.fits(bw, bd)).then(|| {
            format!(
                "The part spans X{:.0}–{:.0} Y{:.0}–{:.0}; {}'s bed is {bw:.0} × {bd:.0} mm",
                part.min_x, part.max_x, part.min_y, part.max_y, p.name
            )
        }),
        (None, Some((bw, bd))) => match (file.bed_width, file.bed_depth) {
            (Some(fw), Some(fd)) if fw > bw || fd > bd => Some(format!(
                "Made for a {fw:.0} × {fd:.0} mm bed; {}'s bed is {bw:.0} × {bd:.0} mm",
                p.name
            )),
            _ => None,
        },
        _ => None,
    };
    if let Some(reason) = too_big {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::TooBig,
            reason,
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 3. Nozzle: abrasive filament needs a hardened nozzle. The loaded spool's
    //    stored `abrasive` flag decides; the file's material string is only used
    //    when no spool is known for that tool (it carries no flag).
    let feeds = snap.feeds(file);
    let needs_hardened = file.tools.iter().any(|t| {
        let feed = feeds.get(&t.index).copied().unwrap_or_default();
        match feed.spool {
            Some(sp) => sp.abrasive,
            None => [
                t.material.as_deref(),
                feed.tray.and_then(|tr| tr.material.as_deref()),
            ]
            .into_iter()
            .any(|m| crate::materials::is_abrasive_filament(m, None)),
        }
    });
    if needs_hardened && !p.hardened_nozzle {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::Nozzle,
            reason: "file uses abrasive filament; printer has no hardened nozzle".into(),
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 4. Nozzle diameter check.
    if let Some(file_nozzle) = file.nozzle_diameter {
        if let Some(caps) = &snap.caps {
            if let Some(printer_nozzle) = caps.nozzle_diameter {
                if (file_nozzle - printer_nozzle).abs() > 0.05 {
                    return CompatResult {
                        printer_id: id,
                        printer_name: name,
                        verdict: Verdict::Nozzle,
                        reason: format!(
                            "file needs {file_nozzle:.2} mm nozzle, printer has {printer_nozzle:.2} mm"
                        ),
                        quick_fix: None,
                        filament: fil,
                        actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
                    };
                }
            }
        }
    }

    // 5. Plate gate: printer isn't plate-clear.
    if !p.plate_clear {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::Plate,
            reason: "clear plate first".into(),
            quick_fix: Some("Plate cleared".into()),
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 6. Busy: printing or paused.
    if *state == PrinterState::Printing || *state == PrinterState::Paused {
        let eta = snap
            .status
            .as_ref()
            .and_then(|s| s.remaining_time)
            .map(|secs| {
                let m = secs / 60;
                if m >= 60 {
                    format!("free in {} h {} m", m / 60, m % 60)
                } else {
                    format!("free in {m} m")
                }
            })
            .unwrap_or_else(|| "busy".into());
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::Busy,
            reason: eta,
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 6b. Waiting for an answer on the printer's own screen (PrusaLink ATTENTION):
    // it starts nothing until someone answers there.
    if snap.status.as_ref().is_some_and(|s| s.waiting_at_printer) {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict: Verdict::Busy,
            reason: "waiting for an answer on its screen".into(),
            quick_fix: None,
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 7a. A swatch is for one spool: that spool, loaded here, or nothing.
    if let Some((verdict, reason, fix)) = swatch_spool_check(file, snap) {
        return CompatResult {
            printer_id: id,
            printer_name: name,
            verdict,
            reason,
            quick_fix: Some(fix),
            filament: fil,
            actions: SendActions::default(),
            group: SendGroup::Cannot,
            unconfirmed: false,
            without_spool: false,
        };
    }

    // 7. Material / spool match: loaded spool (Klipper), AMS trays (Bambu).
    let wanted = || {
        file.tools
            .iter()
            .filter_map(|t| t.material.as_deref())
            .next()
            .unwrap_or("filament")
            .to_owned()
    };
    match fil {
        FilamentMatch::Mismatch if snap.mode.allows(&Verdict::Material) => {
            let reason = match &loaded_note {
                Some(n) => format!("file wants {}; {n}", wanted()),
                None => format!("{} not loaded", wanted()),
            };
            return CompatResult {
                printer_id: id,
                printer_name: name,
                verdict: Verdict::Material,
                reason,
                quick_fix: Some("Load matching spool".into()),
                filament: fil,
                actions: SendActions::default(),
                group: SendGroup::Cannot,
                unconfirmed: false,
                without_spool: false,
            };
        }
        FilamentMatch::Empty if snap.mode.allows(&Verdict::NoSpool) => {
            return CompatResult {
                printer_id: id,
                printer_name: name,
                verdict: Verdict::NoSpool,
                reason: format!("no spool loaded · file wants {}", wanted()),
                quick_fix: Some("Load spool".into()),
                filament: fil,
                actions: SendActions::default(),
                group: SendGroup::Cannot,
                unconfirmed: false,
                without_spool: false,
            };
        }
        _ => {}
    }

    // 8. Ready.
    let mut reason = match (&loaded_note, fil) {
        (Some(n), FilamentMatch::Exact) => format!("idle · {n} · the file's spool"),
        (Some(n), FilamentMatch::Colour) => format!("idle · {n} · material and colour match"),
        (Some(n), FilamentMatch::Material) => format!("idle · {n} · colour differs"),
        (Some(n), _) => format!("idle · {n}"),
        (None, FilamentMatch::Guess) => {
            let guess = file
                .tools
                .iter()
                .find_map(|t| t.spool_id)
                .or(file.suggested_spool_id)
                .map(|g| format!("idle · preset names spool #{g}, nothing loaded is known"))
                .unwrap_or_else(|| "idle".into());
            guess
        }
        (None, _) => snap
            .status
            .as_ref()
            .and_then(|s| {
                s.ams_trays
                    .first()
                    .and_then(|t| t.material.as_deref())
                    .map(|m| format!("idle · {m} loaded"))
            })
            .unwrap_or_else(|| "idle".into()),
    };
    // What the printer itself says is loaded (Prusa): it checks the file against
    // that at start and asks on its screen (dialog 13805), whatever spool Foreman
    // has assigned. A warning, not a block: the printer offers "print anyway".
    if let Some(note) = printer_filament_note(file, snap) {
        reason.push_str(" · ");
        reason.push_str(&note);
    }
    let mut quick_fix = None;
    // Enough filament left on the loaded spool? Files that give only a length (plain
    // G-code headers) count too, weighed as this spool's filament like a reservation.
    for t in &file.tools {
        if let (Some(need), Some(sp)) = (
            crate::usage::Need::of(t.grams, t.mm),
            feeds.get(&t.index).and_then(|f| f.spool),
        ) {
            let g = need.at(sp.grams_per_mm());
            if let Some(left) = sp.left() {
                // By the guaranteed minimum: more than it can hold is not enough (doc 11:
                // block), between the minimum and the maximum it might not be (warning).
                match crate::usage::enough(g, &left) {
                    crate::usage::Enough::No => {
                        return CompatResult {
                            printer_id: id,
                            printer_name: name,
                            verdict: Verdict::NotEnough,
                            reason: format!(
                                "not enough filament: {} left, needs {g:.0} g",
                                crate::usage::range_label(&left)
                            ),
                            quick_fix: Some("Load a fuller spool".into()),
                            filament: fil,
                            actions: SendActions::default(),
                            group: SendGroup::Cannot,
                            unconfirmed: false,
                            without_spool: false,
                        };
                    }
                    crate::usage::Enough::Maybe => {
                        reason.push_str(&format!(
                            " · might not be enough - reweigh to be sure: {} left, needs {g:.0} g",
                            crate::usage::range_label(&left)
                        ));
                        quick_fix.get_or_insert_with(|| "Reweigh the spool to be sure".into());
                    }
                    crate::usage::Enough::Yes => {}
                }
            }
        }
    }

    CompatResult {
        printer_id: id,
        printer_name: name,
        verdict: Verdict::Ready,
        reason,
        quick_fix,
        filament: fil,
        actions: SendActions::default(),
        group: SendGroup::Cannot,
        unconfirmed: false,
        without_spool: false,
    }
}

/// The printer's own report of its loaded filament against the file's material,
/// when they disagree: "⚠ printer reports no filament loaded (file wants PLA): it
/// asks on its screen at start". None when either side doesn't say, or they match.
pub fn printer_filament_note(file: &FileMeta, snap: &PrinterSnapshot) -> Option<String> {
    let reported = snap.status.as_ref()?.printer_material.as_deref()?.trim();
    let wanted = file
        .tools
        .iter()
        .find_map(|t| t.material.as_deref())?
        .trim();
    if wanted.is_empty() || reported.eq_ignore_ascii_case(wanted) {
        return None;
    }
    let has = if reported.is_empty() {
        "no filament loaded".to_owned()
    } else {
        format!("{reported} loaded")
    };
    Some(format!(
        "⚠ printer reports {has} (file wants {wanted}): it asks on its screen at start"
    ))
}

/// Foreman's side of a Prusa "wrong filament" dialog (code XX805, 13805 on an MK4):
/// what the file asks for, the spool Foreman has on tool 0, and what the printer
/// itself reports loaded. One line for the Attention item.
pub fn wrong_filament_context(
    file_name: Option<&str>,
    file: Option<&FileMeta>,
    snap: &PrinterSnapshot,
) -> String {
    let colour = |c: &str| {
        let c = c.trim().trim_start_matches('#');
        if c.is_empty() {
            String::new()
        } else {
            format!(" #{}", c.to_ascii_uppercase())
        }
    };
    let name = file_name.unwrap_or("The file");
    let wants = file
        .and_then(|f| f.tools.first())
        .and_then(|t| {
            let m = t.material.as_deref()?;
            Some(format!(
                "{m}{}",
                t.colour.as_deref().map(colour).unwrap_or_default()
            ))
        })
        .map_or_else(
            || format!("{name} names no filament"),
            |w| format!("{name} wants {w}"),
        );
    let assigned = match snap.spool_for(0) {
        Some(s) => format!(
            "Foreman has spool #{} {} ({}{}) on tool 0",
            s.id,
            s.name,
            s.material.as_deref().unwrap_or("?"),
            s.color_hex.as_deref().map(colour).unwrap_or_default()
        ),
        None => "Foreman has no spool assigned on tool 0".to_owned(),
    };
    let reported = match snap
        .status
        .as_ref()
        .and_then(|s| s.printer_material.as_deref())
    {
        Some("") => "the printer reports no filament loaded".to_owned(),
        Some(m) => format!("the printer reports {m} loaded"),
        None => "the printer doesn't say what is loaded".to_owned(),
    };
    format!("{wants} · {assigned} · {reported}")
}

/// Check all printers for one file.
/// Why this printer must not run this file's G-code, or None:
/// - a Foreman slice made for another printer that doesn't slice with the same
///   machine preset;
/// - a Bambu printer's 3MF on a printer that isn't a Bambu (the reverse is
///   `bambu_control::file_refusal`);
/// - a Klipper printer whose macros don't include one the file calls.
pub fn gcode_refusal(file: &FileMeta, snap: &PrinterSnapshot) -> Option<(Verdict, String)> {
    let p = &snap.printer;
    let bed = snap.caps.as_ref().and_then(|c| c.bed_size);
    if let Some(sf) = &file.sliced_for {
        if sf.printer_id != p.id && !sf.also_fits.contains(&p.id) {
            let made = match (file.bed_width, file.bed_depth) {
                (Some(w), Some(d)) => format!(
                    "Made for {} on a {w:.0} × {d:.0} bed with the {} profile.",
                    sf.printer_name, sf.machine
                ),
                _ => format!(
                    "Made for {} with the {} profile.",
                    sf.printer_name, sf.machine
                ),
            };
            let why = match (file.part, bed) {
                (Some(part), Some((bw, bd))) if !part.fits(bw, bd) => {
                    let (cx, cy) = part.center();
                    format!(
                        " The part is placed around X{cx:.0} Y{cy:.0}, which is off {}'s {bw:.0} × {bd:.0} bed.",
                        p.name
                    )
                }
                _ => format!(
                    " {} has its own profile (bed, speeds, start G-code), so it needs its own slice.",
                    p.name
                ),
            };
            return Some((Verdict::Gcode, format!("{made}{why}")));
        }
    }
    let bambu_file = file.format == "3mf"
        && (file.printer_model_id.is_some()
            || file
                .slicer
                .as_deref()
                .is_some_and(|s| s.to_ascii_lowercase().contains("bambu")))
        && !file.plates.is_empty();
    if bambu_file && p.firmware != FirmwareKind::Bambu {
        return Some((
            Verdict::Gcode,
            format!(
                "This file was sliced for a Bambu Lab printer; {} can't run it.",
                p.name
            ),
        ));
    }
    if p.firmware == FirmwareKind::Moonraker && file.format == "gcode" {
        let macros = snap.caps.as_ref().map(|c| &c.macros[..]).unwrap_or(&[]);
        // An empty list: not read from the printer yet, so nothing to check against.
        if !macros.is_empty() {
            let missing = crate::klipper_macros::missing(&file.commands, macros);
            if !missing.is_empty() {
                return Some((
                    Verdict::Macros,
                    crate::klipper_macros::reason(&missing, &p.name, macros),
                ));
            }
        }
    }
    None
}

/// Slots of the spools a file names (`tool → slot`): a swatch's spool, or a tool's
/// own spool, wherever it is assigned on this printer. Send's AMS mapping and
/// [`PrinterSnapshot::feeds`] use these before matching by material.
pub fn pinned_slots(file: &FileMeta, loaded: &[LoadedSlot]) -> Vec<(u32, u32)> {
    let sf = file.sliced_for.as_ref();
    let swatch = sf.and_then(|s| s.swatch_spool.as_ref()).map(|s| s.id);
    // Sliced in Foreman for this printer: the slots picked in the Slicer.
    let here = sf.filter(|s| loaded.first().is_some_and(|l| l.printer_id == s.printer_id));
    file.tools
        .iter()
        .filter_map(|t| {
            if let Some(want) = swatch.or(t.spool_id) {
                if let Some(slot) = loaded.iter().find(|l| l.spool_id == Some(want)) {
                    return Some((t.index, slot.tool));
                }
                if swatch.is_some() {
                    return None;
                }
            }
            let picked = here?.slots.get(t.index as usize).copied().flatten()?;
            loaded
                .iter()
                .any(|l| l.tool == picked)
                .then_some((t.index, picked))
        })
        .collect()
}

/// A swatch made with one spool prints only with that spool: (verdict, reason, fix)
/// when it isn't what this printer would print from.
fn swatch_spool_check(
    file: &FileMeta,
    snap: &PrinterSnapshot,
) -> Option<(Verdict, String, String)> {
    let sw = file.sliced_for.as_ref()?.swatch_spool.as_ref()?;
    if !snap.mode.tracks_spools() {
        return None;
    }
    let tool = file.tools.first().map_or(0, |t| t.index);
    let feeds = snap.feeds(file);
    let feed = feeds.get(&tool);
    match feed.and_then(|f| f.spool) {
        Some(sp) if sp.id == sw.id => {
            // Bambu: the AMS's own report for that slot should agree with the spool.
            let tray = feed.and_then(|f| f.tray)?;
            let have = tray.material.as_deref().unwrap_or("");
            let want = sp.material.as_deref().unwrap_or("");
            let colour_off = match (tray.color.as_deref(), sp.colours().first()) {
                (Some(c), Some(h)) => filament::hex_distance(c, h)
                    .is_some_and(|d| d > filament::COLOUR_MATCH_DISTANCE),
                _ => false,
            };
            if !have.is_empty() && !want.is_empty() && !filament::materials_match(want, have) {
                return Some((
                    Verdict::Material,
                    format!(
                        "{} is assigned to {}, but the AMS reports {have} there. Check the slot, then set it again.",
                        sw.name,
                        slot_name(tray.slot)
                    ),
                    format!("Load {}", sw.name),
                ));
            }
            if colour_off {
                return Some((
                    Verdict::Material,
                    format!(
                        "{} is assigned to {}, but the AMS reports another colour there. Check the slot, then set it again.",
                        sw.name,
                        slot_name(tray.slot)
                    ),
                    format!("Load {}", sw.name),
                ));
            }
            None
        }
        Some(other) => Some((
            Verdict::Material,
            format!(
                "Wrong spool: the swatch is for {}, {} is loaded.",
                sw.name,
                other.label()
            ),
            format!("Load {}", sw.name),
        )),
        None => Some((
            Verdict::NoSpool,
            format!("Load {}: this swatch is for that spool.", sw.name),
            format!("Load {}", sw.name),
        )),
    }
}

fn slot_name(slot: u32) -> String {
    if slot == EXTERNAL_SLOT {
        "the external holder".into()
    } else {
        format!("AMS {} slot {}", slot / 4 + 1, slot % 4 + 1)
    }
}

/// Spool assignment is the only blocker: the same check with spools left out (as
/// with tracking Off) says Ready. Never with a hard blocker (offline, busy, plate not
/// cleared, too big, nozzle, unsupported): those stay in the spool-blind check too.
pub fn without_spool_ok(file: &FileMeta, snap: &PrinterSnapshot, verdict: &Verdict) -> bool {
    // A swatch is for its spool: never printed without it.
    if file
        .sliced_for
        .as_ref()
        .is_some_and(|s| s.swatch_spool.is_some())
    {
        return false;
    }
    if !matches!(verdict, Verdict::NoSpool | Verdict::Material) {
        return false;
    }
    let blind = PrinterSnapshot {
        mode: FilamentMode::Off,
        ..snap.clone()
    };
    let view = blind.for_mode();
    check_view(file, &view).verdict == Verdict::Ready
}

pub fn check_all(file: &FileMeta, printers: &[PrinterSnapshot]) -> Vec<CompatResult> {
    let mut results: Vec<CompatResult> = printers.iter().map(|snap| check(file, snap)).collect();
    // Sort: Ready first, then Busy, Plate, Material, NoSpool, TooBig, Nozzle, Offline, Unsupported.
    results.sort_by_key(|r| verdict_order(&r.verdict));
    results
}

fn verdict_order(v: &Verdict) -> u8 {
    match v {
        Verdict::Ready => 0,
        Verdict::Busy => 1,
        Verdict::Plate => 2,
        Verdict::Material => 3,
        Verdict::NoSpool => 4,
        Verdict::NotEnough => 5,
        Verdict::TooBig => 6,
        Verdict::Nozzle => 7,
        Verdict::Offline => 8,
        Verdict::Unsupported => 9,
        Verdict::CloudOnly => 10,
        Verdict::Gcode => 11,
        Verdict::Macros => 12,
    }
}

/// How well the loaded filament matches the file, per tool: +4 exact spool,
/// +3 material and colour, +2 material. 0 when nothing loaded is known.
/// The fleet queue prefers the highest score.
pub fn filament_score(file: &FileMeta, snap: &PrinterSnapshot) -> u32 {
    let view = snap.for_mode();
    let snap: &PrinterSnapshot = &view;
    let feeds = snap.feeds(file);
    file.tools
        .iter()
        .map(|tool| {
            let found = match feeds.get(&tool.index) {
                Some(Feed {
                    spool: Some(sp), ..
                }) => spool_match(tool, sp),
                Some(Feed {
                    tray: Some(tray), ..
                }) => tray_match(tool, tray),
                _ => return 0,
            };
            match found {
                FilamentMatch::Exact => 4,
                FilamentMatch::Colour => 3,
                FilamentMatch::Material => 2,
                _ => 0,
            }
        })
        .sum()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{FirmwareKind, ToolUsage};

    fn make_printer(id: i64, name: &str) -> Printer {
        Printer {
            id,
            name: name.into(),
            firmware: FirmwareKind::Moonraker,
            primary_url: None,
            api_key: None,
            serial_number: None,
            access_code: None,
            username: None,
            marlin: None,
            camera_url: None,
            connect_linked: false,
            tls_fingerprint: None,
            tags: vec![],
            hardened_nozzle: false,
            slicer_profiles: vec![],
            sort_order: 0,
            fail_after_checks: 3,
            return_after_secs: 60,
            plate_clear: true,
            auto_start_from_queue: true,
            usage_reporter: Default::default(),
            bambu_account_id: None,
            bambu_firmware: None,
            lan_developer_mode: false,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    fn make_caps(bw: f64, bd: f64) -> PrinterCapabilities {
        PrinterCapabilities {
            bed_size: Some((bw, bd)),
            ..Default::default()
        }
    }

    fn make_status(state: PrinterState) -> PrinterStatus {
        PrinterStatus {
            state,
            ..Default::default()
        }
    }

    fn make_meta() -> FileMeta {
        FileMeta {
            format: "gcode".into(),
            parse_status: "ok".into(),
            tools: vec![ToolUsage {
                index: 0,
                material: Some("PLA".into()),
                colour: Some("#FFFFFF".into()),
                grams: Some(50.0),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn offline_printer() {
        let meta = make_meta();
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: None,
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Offline);
    }

    #[test]
    fn bed_too_small() {
        let mut meta = make_meta();
        meta.bed_width = Some(300.0);
        meta.bed_depth = Some(300.0);
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::TooBig);
    }

    #[test]
    fn hardened_nozzle_needed() {
        let mut meta = make_meta();
        meta.tools[0].material = Some("PA12-CF".into());
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Nozzle);
    }

    #[test]
    fn hardened_nozzle_ok() {
        let mut meta = make_meta();
        meta.tools[0].material = Some("PA12-CF".into());
        let mut printer = make_printer(1, "V0");
        printer.hardened_nozzle = true;
        let snap = PrinterSnapshot {
            printer,
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Ready);
    }

    #[test]
    fn plate_not_clear() {
        let meta = make_meta();
        let mut printer = make_printer(1, "V0");
        printer.plate_clear = false;
        let snap = PrinterSnapshot {
            printer,
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Plate);
        assert!(r.quick_fix.is_some());
    }

    #[test]
    fn busy_printer() {
        let meta = make_meta();
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Printing)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Busy);
    }

    #[test]
    fn ams_material_mismatch() {
        let meta = make_meta(); // needs PLA
        let mut status = make_status(PrinterState::Idle);
        status.ams_trays = vec![AmsTray {
            slot: 0,
            color: Some("FF0000".into()),
            material: Some("PETG".into()),
            remaining: Some(80),
        }];
        let snap = PrinterSnapshot {
            printer: make_printer(1, "X1C"),
            caps: Some(make_caps(256.0, 256.0)),
            status: Some(status),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Material);
    }

    #[test]
    fn ams_material_match() {
        let meta = make_meta(); // needs PLA
        let mut status = make_status(PrinterState::Idle);
        status.ams_trays = vec![AmsTray {
            slot: 0,
            color: Some("FFFFFF".into()),
            material: Some("PLA".into()),
            remaining: Some(90),
        }];
        let snap = PrinterSnapshot {
            printer: make_printer(1, "X1C"),
            caps: Some(make_caps(256.0, 256.0)),
            status: Some(status),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Ready);
    }

    fn swatch_for(spool: i64) -> FileMeta {
        let mut m = make_meta(); // PLA
        m.sliced_for = Some(crate::domain::SlicedFor {
            printer_id: 1,
            printer_name: "V0".into(),
            machine: "Voron 0.1 0.4 nozzle".into(),
            nozzle: Some(0.4),
            also_fits: vec![],
            sources: vec![],
            copies: vec![],
            process: None,
            overrides: Default::default(),
            swatch_spool: Some(crate::domain::SwatchSpool {
                id: spool,
                name: format!("#{spool} PLA Basic White"),
            }),
            slots: Vec::new(),
        });
        m
    }

    /// A swatch is for one spool: Ready only with that spool, "Load …" when it
    /// isn't loaded, "Wrong spool" for another spool of the same material, and
    /// never "Print without a spool".
    #[test]
    fn a_swatch_asks_for_its_own_spool() {
        let file = swatch_for(5);
        // Loaded.
        let r = check(
            &file,
            &idle_klipper(vec![klipper_slot(Some(pla_white(5, 800.0)))]),
        );
        assert_eq!(r.verdict, Verdict::Ready, "{}", r.reason);
        // Nothing loaded.
        let r = check(&file, &idle_klipper(vec![klipper_slot(None)]));
        assert_eq!(r.verdict, Verdict::NoSpool);
        assert_eq!(
            r.reason,
            "Load #5 PLA Basic White: this swatch is for that spool."
        );
        assert_eq!(r.quick_fix.as_deref(), Some("Load #5 PLA Basic White"));
        assert!(!r.without_spool);
        // Another PLA White spool: still the wrong one.
        let r = check(
            &file,
            &idle_klipper(vec![klipper_slot(Some(pla_white(6, 800.0)))]),
        );
        assert_eq!(r.verdict, Verdict::Material);
        assert_eq!(
            r.reason,
            "Wrong spool: the swatch is for #5 PLA Basic White, #6 PLA Basic White is loaded."
        );
        assert!(!r.without_spool);
        assert_eq!(r.group, SendGroup::Fix);
    }

    /// On a Bambu the swatch prints from the slot its spool is assigned to, even when
    /// another slot reports a closer colour; a slot whose report disagrees warns.
    #[test]
    fn a_slice_prints_from_the_slot_picked_in_the_slicer() {
        let slot = |tool, colour: &str| LoadedSlot {
            printer_id: 1,
            printer_name: "A1".into(),
            tool,
            label: format!("AMS 1 · slot {}", tool + 1),
            spool_id: None,
            spool: None,
            tray: None,
            writable: true,
            read_only_reason: None,
            usage: None,
            usage_label: Some(colour.into()),
            usage_hint: None,
            printer_write: None,
            assumed: None,
        };
        let loaded: Vec<LoadedSlot> = ["blue", "white", "brown", "black"]
            .iter()
            .enumerate()
            .map(|(i, c)| slot(i as u32, c))
            .collect();
        // One filament, picked from each slot in turn: printed from that slot.
        for picked in 0..4u32 {
            let mut file = make_meta();
            file.sliced_for = swatch_for(5).sliced_for.map(|mut s| {
                s.swatch_spool = None;
                s.slots = vec![Some(picked)];
                s
            });
            assert_eq!(
                pinned_slots(&file, &loaded),
                vec![(file.tools[0].index, picked)],
                "slot {}",
                picked + 1
            );
        }
        // Sliced for another printer: nothing pinned here.
        let mut file = make_meta();
        file.sliced_for = swatch_for(5).sliced_for.map(|mut s| {
            s.swatch_spool = None;
            s.printer_id = 2;
            s.slots = vec![Some(0)];
            s
        });
        assert!(pinned_slots(&file, &loaded).is_empty());
        // A slot that isn't there any more: left to the colour match.
        let mut file = make_meta();
        file.sliced_for = swatch_for(5).sliced_for.map(|mut s| {
            s.swatch_spool = None;
            s.slots = vec![Some(7)];
            s
        });
        assert!(pinned_slots(&file, &loaded).is_empty());
    }

    #[test]
    fn a_swatch_on_the_ams_uses_its_spools_slot() {
        let tray = |slot, material: &str, color: &str| AmsTray {
            slot,
            color: Some(color.into()),
            material: Some(material.into()),
            remaining: None,
        };
        let slot = |tool, spool: Option<SpoolFacts>| LoadedSlot {
            printer_id: 1,
            printer_name: "A1".into(),
            tool,
            label: String::new(),
            spool_id: spool.as_ref().map(|s| s.id),
            spool,
            tray: None,
            writable: true,
            read_only_reason: None,
            usage: None,
            usage_label: None,
            usage_hint: None,
            printer_write: None,
            assumed: None,
        };
        let mut file = swatch_for(5);
        file.format = "3mf".into();
        file.plates = vec![crate::domain::PlateSummary {
            index: 1,
            print_time_secs: None,
            weight_g: None,
            tools: file.tools.clone(),
        }];
        let mut status = make_status(PrinterState::Idle);
        status.ams_trays = vec![tray(0, "PLA", "FAFAFA"), tray(2, "PLA", "FAFAFA")];
        let mut printer = make_printer(1, "A1");
        printer.firmware = FirmwareKind::Bambu;
        printer.lan_developer_mode = true;
        let snap = PrinterSnapshot {
            printer,
            caps: Some(make_caps(256.0, 256.0)),
            status: Some(status),
            loaded: vec![
                slot(0, Some(pla_white(6, 800.0))),
                slot(2, Some(pla_white(5, 800.0))),
            ],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        assert_eq!(
            pinned_slots(&file, &snap.loaded),
            vec![(file.tools[0].index, 2)]
        );
        let r = check(&file, &snap);
        assert_eq!(r.verdict, Verdict::Ready, "{}", r.reason);
        // The AMS says slot 3 holds PETG: check the slot.
        let mut wrong = snap.clone();
        if let Some(s) = wrong.status.as_mut() {
            s.ams_trays[1] = tray(2, "PETG", "FAFAFA");
        }
        let r = check(&file, &wrong);
        assert_eq!(r.verdict, Verdict::Material);
        assert!(
            r.reason.contains("AMS 1 slot 3, but the AMS reports PETG"),
            "{}",
            r.reason
        );
    }

    /// A file's tool 0 is not AMS slot 1: it prints from the slot that has its
    /// material, and another slot's assigned spool doesn't make that one empty.
    #[test]
    fn ams_judges_the_slot_the_file_would_print_from() {
        let tray = |slot, material: &str| AmsTray {
            slot,
            color: Some("FFFFFF".into()),
            material: Some(material.into()),
            remaining: None,
        };
        let mut status = make_status(PrinterState::Idle);
        status.ams_trays = vec![tray(0, "PETG"), tray(1, "PLA")];
        let mut printer = make_printer(1, "A1");
        printer.firmware = FirmwareKind::Bambu;
        printer.lan_developer_mode = true;
        let slot = |tool, spool: Option<SpoolFacts>| LoadedSlot {
            printer_id: 1,
            printer_name: "A1".into(),
            tool,
            label: String::new(),
            spool_id: spool.as_ref().map(|s| s.id),
            spool,
            tray: None,
            writable: true,
            read_only_reason: None,
            usage: None,
            usage_label: None,
            usage_hint: None,
            printer_write: None,
            assumed: None,
        };
        let petg = SpoolFacts {
            id: 9,
            material: Some("PETG".into()),
            remaining_weight: Some(1.0),
            ..Default::default()
        };
        let mut meta = make_meta(); // needs PLA
        meta.format = "3mf".into();
        meta.plates = vec![crate::domain::PlateSummary {
            index: 1,
            print_time_secs: None,
            weight_g: None,
            tools: meta.tools.clone(),
        }];
        let mut snap = PrinterSnapshot {
            printer,
            caps: Some(make_caps(256.0, 256.0)),
            status: Some(status),
            loaded: vec![slot(0, Some(petg.clone())), slot(1, None)],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Ready, "{}", r.reason);
        assert!(r.unconfirmed);

        // A spool assigned to that slot is judged, amount left and all.
        let pla = SpoolFacts {
            material: Some("PLA".into()),
            ..petg
        };
        snap.loaded = vec![slot(0, None), slot(1, Some(pla))];
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::NotEnough, "{}", r.reason);
        assert!(!r.unconfirmed);
    }

    #[test]
    fn ready_idle_klipper() {
        let meta = make_meta();
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Ready);
    }

    /// Idle but waiting for an answer on its screen (PrusaLink ATTENTION): no job.
    #[test]
    fn waiting_at_printer_takes_no_job() {
        let snap = PrinterSnapshot {
            printer: make_printer(1, "MK4"),
            caps: Some(make_caps(250.0, 210.0)),
            status: Some(PrinterStatus {
                waiting_at_printer: true,
                ..make_status(PrinterState::Idle)
            }),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&make_meta(), &snap);
        assert_eq!(r.verdict, Verdict::Busy);
        assert_eq!(r.reason, "waiting for an answer on its screen");
        // Can be queued for it, like a busy printer; nothing starts there meanwhile.
        assert_eq!(r.group, SendGroup::Now);
    }

    #[test]
    fn check_all_sorted() {
        let meta = make_meta();
        let snaps = vec![
            PrinterSnapshot {
                printer: make_printer(1, "Offline"),
                caps: None,
                status: None,
                loaded: vec![],
                mode: FilamentMode::Full,
                reach: Reach::Lan,
            },
            PrinterSnapshot {
                printer: make_printer(2, "Idle"),
                caps: Some(make_caps(120.0, 120.0)),
                status: Some(make_status(PrinterState::Idle)),
                loaded: vec![],
                mode: FilamentMode::Full,
                reach: Reach::Lan,
            },
            PrinterSnapshot {
                printer: make_printer(3, "Printing"),
                caps: Some(make_caps(120.0, 120.0)),
                status: Some(make_status(PrinterState::Printing)),
                loaded: vec![],
                mode: FilamentMode::Full,
                reach: Reach::Lan,
            },
        ];
        let results = check_all(&meta, &snaps);
        assert_eq!(results[0].verdict, Verdict::Ready);
        assert_eq!(results[1].verdict, Verdict::Busy);
        assert_eq!(results[2].verdict, Verdict::Offline);
    }

    #[test]
    fn nozzle_diameter_mismatch() {
        let mut meta = make_meta();
        meta.nozzle_diameter = Some(0.6);
        let snap = PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(PrinterCapabilities {
                bed_size: Some((120.0, 120.0)),
                nozzle_diameter: Some(0.4),
                ..Default::default()
            }),
            status: Some(make_status(PrinterState::Idle)),
            loaded: vec![],
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        };
        let r = check(&meta, &snap);
        assert_eq!(r.verdict, Verdict::Nozzle);
    }

    fn klipper_slot(spool: Option<SpoolFacts>) -> LoadedSlot {
        LoadedSlot {
            printer_id: 1,
            printer_name: "V0".into(),
            tool: 0,
            label: "T0".into(),
            spool_id: spool.as_ref().map(|s| s.id),
            spool,
            tray: None,
            writable: true,
            read_only_reason: None,
            usage: None,
            usage_label: None,
            usage_hint: None,
            printer_write: None,
            assumed: None,
        }
    }

    fn pla_white(id: i64, grams: f64) -> SpoolFacts {
        SpoolFacts {
            id,
            name: "PLA Basic White".into(),
            material: Some("PLA".into()),
            color_hex: Some("FAFAFA".into()),
            remaining_weight: Some(grams),
            ..Default::default()
        }
    }

    #[test]
    fn printer_features_per_driver_and_path() {
        let mut p = idle_klipper(vec![]).printer;
        // Klipper over LAN: everything (camera only when it reports one).
        let k = printer_features(&p, Reach::Lan, true, true);
        assert_eq!(
            k,
            PrinterFeatures {
                watch_only: false,
                console: true,
                macros: true,
                jog: true,
                z_babystep: true,
                motors_off: true,
                extruder: true,
                set_temps: true,
                print_control: true,
                webcam: true,
                files: true,
                terminal: true,
                send: true,
                native_ui: true,
                speed_levels: false,
                fans: false,
                console_send_only: false,
            }
        );
        assert!(!printer_features(&p, Reach::Lan, false, true).webcam);
        // No web UI answered: no button.
        assert!(!printer_features(&p, Reach::Lan, true, false).native_ui);

        // Bambu over LAN without proof of control (no firmware known): only what is
        // watched; no SSH; camera if reported; never a native web UI.
        p.firmware = FirmwareKind::Bambu;
        let b = printer_features(&p, Reach::Lan, false, true);
        assert_eq!(
            b,
            PrinterFeatures {
                watch_only: true,
                ..PrinterFeatures::default()
            }
        );
        assert!(printer_features(&p, Reach::Lan, true, true).webcam);
        // Proven (an A1 below the cutoff): print control, temperatures, jog, a send-only
        // console, speed levels, fans and Send; still no SSH, macros or babystep.
        p.serial_number = Some("03900000000".into());
        p.bambu_firmware = Some("01.04.00.00".into());
        let proven = printer_features(&p, Reach::Lan, true, true);
        assert_eq!(
            proven,
            PrinterFeatures {
                watch_only: false,
                console: true,
                jog: true,
                motors_off: true,
                extruder: true,
                set_temps: true,
                print_control: true,
                webcam: true,
                send: true,
                speed_levels: true,
                fans: true,
                console_send_only: true,
                ..PrinterFeatures::default()
            }
        );
        p.serial_number = None;
        p.bambu_firmware = None;

        // Cloud only: watch-only, and no camera even if one is known.
        let c = printer_features(&p, Reach::Cloud, true, true);
        assert_eq!(
            c,
            PrinterFeatures {
                watch_only: true,
                ..PrinterFeatures::default()
            }
        );
        // PrusaLink: send and print control (pause / resume / cancel), its web UI
        // where it answered; no console, jog, motors, extruder, temperatures,
        // macros, babystep, SSH, or camera (none over PrusaLink).
        p.firmware = FirmwareKind::Prusalink;
        assert_eq!(
            printer_features(&p, Reach::Lan, false, true),
            PrinterFeatures {
                print_control: true,
                send: true,
                native_ui: true,
                ..PrinterFeatures::default()
            }
        );
        assert!(!printer_features(&p, Reach::Lan, false, false).native_ui);
        // Paired with Foreman Connect: G-code, so console, jog, motors, extruder and
        // temperatures too (still no macros or babystep: no Klipper).
        p.connect_linked = true;
        let linked = printer_features(&p, Reach::Lan, false, false);
        assert!(linked.console && linked.jog && linked.motors_off && linked.extruder);
        assert!(linked.set_temps && linked.print_control);
        assert!(!linked.macros && !linked.z_babystep && !linked.terminal);
        p.connect_linked = false;
        assert_eq!(
            native_ui_candidate(
                &FirmwareKind::Prusalink,
                "http://10.0.0.11:8081",
                Reach::Lan
            )
            .as_deref(),
            Some("http://10.0.0.11:8081/")
        );
        assert_eq!(
            web_ui_kind("<html><head><title>PrusaLink</title></head></html>"),
            Some("PrusaLink")
        );
        // Prusa firmware sends its page gzipped even unasked; cut short still reads.
        let gz = {
            use std::io::Write as _;
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(
                b"<!DOCTYPE html><html><head><title>PrusaLink</title></head><body>x</body></html>",
            )
            .expect("gzip");
            e.finish().expect("gzip")
        };
        assert_eq!(web_ui_kind(&page_text(&gz)), Some("PrusaLink"));
        assert_eq!(
            web_ui_kind(&page_text(&gz[..gz.len() - 8])),
            Some("PrusaLink")
        );
        assert_eq!(
            page_text(b"<title>Mainsail</title>"),
            "<title>Mainsail</title>"
        );

        // Marlin over TCP: console, jog, motors, extruder, temperatures, print
        // control and send; no macros, babystep, SSH files/terminal, camera ("No
        // camera") or web UI, whatever the caller found.
        p.firmware = FirmwareKind::MarlinTcp;
        assert_eq!(
            printer_features(&p, Reach::Lan, true, true),
            PrinterFeatures {
                console: true,
                jog: true,
                motors_off: true,
                extruder: true,
                set_temps: true,
                print_control: true,
                send: true,
                ..PrinterFeatures::default()
            }
        );
        assert_eq!(
            native_ui_candidate(&FirmwareKind::MarlinTcp, "10.0.0.11:8099", Reach::Lan),
            None
        );
        // A camera set by hand gives any printer a camera, over any reach.
        p.camera_url = Some("http://10.0.0.70/snap.jpg".into());
        assert!(printer_features(&p, Reach::Lan, false, false).webcam);
        let mut prusa = p.clone();
        prusa.firmware = FirmwareKind::Prusalink;
        assert!(printer_features(&prusa, Reach::Lan, false, false).webcam);
        p.camera_url = None;

        // The features agree with the one control rule.
        for (fw, reach) in [
            (FirmwareKind::MarlinTcp, Reach::Lan),
            (FirmwareKind::Prusalink, Reach::Lan),
            (FirmwareKind::Moonraker, Reach::Lan),
            (FirmwareKind::Bambu, Reach::Lan),
            (FirmwareKind::Bambu, Reach::Cloud),
        ] {
            p.firmware = fw;
            let f = printer_features(&p, reach, true, true);
            assert_eq!(f.watch_only, control_refusal(&p, reach).is_some());
            assert_eq!(f.send, !f.watch_only);
        }
    }

    #[test]
    fn native_ui_for_klipper_and_octoprint_over_lan() {
        let m = FirmwareKind::Moonraker;
        // Moonraker's own port maps to the web port; path and query are dropped.
        assert_eq!(
            native_ui_candidate(&m, "http://10.0.0.11:7125", Reach::Lan).as_deref(),
            Some("http://10.0.0.11/")
        );
        assert_eq!(
            native_ui_candidate(&m, "http://10.0.0.177", Reach::Lan).as_deref(),
            Some("http://10.0.0.177/")
        );
        assert_eq!(
            native_ui_candidate(&m, "10.0.0.5:7125", Reach::Lan).as_deref(),
            Some("http://10.0.0.5/")
        );
        assert_eq!(
            native_ui_candidate(&m, "https://voron.local:8443/api?x=1", Reach::Lan).as_deref(),
            Some("https://voron.local:8443/")
        );
        // Nothing to open: no address, cloud path, Bambu, other firmware, junk.
        assert_eq!(native_ui_candidate(&m, "  ", Reach::Lan), None);
        assert_eq!(
            native_ui_candidate(&m, "http://10.0.0.11", Reach::Cloud),
            None
        );
        assert_eq!(
            native_ui_candidate(&FirmwareKind::Bambu, "10.0.0.249", Reach::Lan),
            None
        );
        // OctoPrint: its own address, path prefix kept (served under /octoprint/).
        assert_eq!(
            native_ui_candidate(&FirmwareKind::Octoprint, "http://op", Reach::Lan).as_deref(),
            Some("http://op/")
        );
        assert_eq!(
            native_ui_candidate(&FirmwareKind::Octoprint, "http://pi/octoprint/", Reach::Lan)
                .as_deref(),
            Some("http://pi/octoprint/")
        );
        assert_eq!(native_ui_candidate(&m, "ftp://x", Reach::Lan), None);
    }

    #[test]
    fn web_ui_kind_from_title() {
        assert_eq!(
            web_ui_kind("<html><head><title>Mainsail</title></head>"),
            Some("Mainsail")
        );
        assert_eq!(
            web_ui_kind("<TITLE lang=en>Voron · Fluidd</TITLE>"),
            Some("Fluidd")
        );
        assert_eq!(web_ui_kind("<title>nginx</title> mainsail"), None);
        assert_eq!(web_ui_kind("{\"result\":{}}"), None);
    }

    #[test]
    fn verdict_decides_send_actions() {
        let a = |v: Verdict| {
            let s = v.actions();
            (s.print_now, s.needs_plate_confirm, s.queue)
        };
        assert_eq!(a(Verdict::Ready), (true, false, true));
        assert_eq!(a(Verdict::Plate), (true, true, true));
        for v in [
            Verdict::Busy,
            Verdict::Material,
            Verdict::NoSpool,
            Verdict::NotEnough,
            Verdict::Offline,
        ] {
            assert_eq!(a(v.clone()), (false, false, true), "{v:?}");
        }
        // Watch-only (Unsupported, CloudOnly) never takes a queued job.
        for v in [
            Verdict::TooBig,
            Verdict::Nozzle,
            Verdict::Unsupported,
            Verdict::CloudOnly,
        ] {
            assert_eq!(a(v.clone()), (false, false, false), "{v:?}");
        }
        // check() always fills the result's actions from its verdict.
        let meta = make_meta();
        let mut bambu = idle_klipper(vec![]);
        bambu.printer.firmware = FirmwareKind::Bambu;
        let r = check(&meta, &bambu);
        assert_eq!(r.actions, SendActions::default());
        bambu.reach = Reach::Cloud;
        let r = check(&meta, &bambu);
        assert_eq!(r.verdict, Verdict::CloudOnly);
        assert_eq!(r.actions, SendActions::default());
        // Watch-only wins over offline: an offline Bambu still can't be queued to.
        bambu.reach = Reach::Lan;
        bambu.status = None;
        assert!(!check(&meta, &bambu).actions.queue);
        let r = check(&meta, &idle_klipper(vec![]));
        assert!(r.actions.print_now);
    }

    #[test]
    fn verdict_decides_send_group() {
        for v in [Verdict::Ready, Verdict::Plate, Verdict::Busy] {
            assert_eq!(v.group(), SendGroup::Now, "{v:?}");
        }
        for v in [
            Verdict::Material,
            Verdict::NoSpool,
            Verdict::NotEnough,
            Verdict::Offline,
        ] {
            assert_eq!(v.group(), SendGroup::Fix, "{v:?}");
            // A spool fix or an offline printer never offers Print now; the file
            // can still wait in the queue.
            assert!(!v.actions().print_now && v.actions().queue, "{v:?}");
        }
        for v in [
            Verdict::TooBig,
            Verdict::Nozzle,
            Verdict::Unsupported,
            Verdict::CloudOnly,
        ] {
            assert_eq!(v.group(), SendGroup::Cannot, "{v:?}");
            assert!(!v.actions().print_now && !v.actions().queue, "{v:?}");
        }
        // check() always fills the group from its verdict.
        let meta = make_meta();
        let r = check(&meta, &idle_klipper(vec![]));
        assert_eq!(r.group, r.verdict.group());
        let mut offline = idle_klipper(vec![]);
        offline.status = None;
        let r = check(&meta, &offline);
        assert_eq!(
            (r.verdict.clone(), r.group),
            (Verdict::Offline, SendGroup::Fix)
        );
        assert_eq!(r.reason, OFFLINE);
        let mut bambu = idle_klipper(vec![]);
        bambu.printer.firmware = FirmwareKind::Bambu;
        assert_eq!(check(&meta, &bambu).group, SendGroup::Cannot);
    }

    #[test]
    fn reach_decides_what_can_be_sent_in_one_place() {
        let klipper = idle_klipper(vec![]);
        let meta = make_meta();
        assert_eq!(check(&meta, &klipper).verdict, Verdict::Ready);

        let mut bambu = idle_klipper(vec![]);
        bambu.printer.firmware = FirmwareKind::Bambu;
        let r = check(&meta, &bambu);
        // No serial, no firmware: nothing proves control.
        assert_eq!(
            (r.verdict, r.reason.as_str()),
            (
                Verdict::Unsupported,
                crate::drivers::bambu_control::NEEDS_DEVELOPER_MODE
            )
        );

        // An A1 (serial 039…) on 01.04 is proven controllable; on 01.07 it is not,
        // unless the owner ticked LAN Developer Mode.
        bambu.printer.serial_number = Some("03900000000".into());
        bambu.printer.bambu_firmware = Some("01.04.00.00".into());
        assert_eq!(control_refusal(&bambu.printer, Reach::Lan), None);
        assert!(printer_features(&bambu.printer, Reach::Lan, false, false).send);
        bambu.printer.bambu_firmware = Some("01.07.00.00".into());
        assert!(control_refusal(&bambu.printer, Reach::Lan).is_some());
        assert!(printer_features(&bambu.printer, Reach::Lan, false, false).watch_only);
        bambu.printer.lan_developer_mode = true;
        assert_eq!(control_refusal(&bambu.printer, Reach::Lan), None);
        // Firmware not reported yet: watch-only.
        bambu.printer.lan_developer_mode = false;
        bambu.printer.bambu_firmware = None;
        assert_eq!(
            control_refusal(&bambu.printer, Reach::Lan).map(|(_, r)| r),
            Some(crate::drivers::bambu_control::FIRMWARE_UNKNOWN)
        );
        // Both P1S printers (01P…) on a recent firmware: watch-only.
        bambu.printer.serial_number = Some("01P00000000".into());
        bambu.printer.bambu_firmware = Some("01.09.00.00".into());
        assert!(printer_features(&bambu.printer, Reach::Lan, false, false).watch_only);
        bambu.printer.serial_number = None;
        bambu.printer.bambu_firmware = None;

        // Same printer, reachable only over Bambu Cloud: watch, can't send.
        bambu.reach = Reach::Cloud;
        let r = check(&meta, &bambu);
        assert_eq!(
            (r.verdict, r.reason.as_str()),
            (Verdict::CloudOnly, CLOUD_ONLY)
        );
        // ...even while it reports offline or busy: the path decides first.
        bambu.status = None;
        assert_eq!(check(&meta, &bambu).verdict, Verdict::CloudOnly);
        // The verdict exists in every filament mode.
        for m in [
            FilamentMode::Full,
            FilamentMode::External,
            FilamentMode::Off,
        ] {
            assert!(m.policy().verdicts.contains(&Verdict::CloudOnly));
        }
    }

    fn idle_klipper(loaded: Vec<LoadedSlot>) -> PrinterSnapshot {
        PrinterSnapshot {
            printer: make_printer(1, "V0"),
            caps: Some(make_caps(120.0, 120.0)),
            status: Some(make_status(PrinterState::Idle)),
            loaded,
            mode: FilamentMode::Full,
            reach: Reach::Lan,
        }
    }

    #[test]
    fn loaded_spool_improves_on_the_preset_guess() {
        let mut meta = make_meta(); // PLA #FFFFFF 50 g
        meta.tools[0].spool_id = Some(9);
        // No [spoolman] link: only the preset hint.
        let before = check(&meta, &idle_klipper(vec![]));
        assert_eq!(before.verdict, Verdict::Ready);
        assert_eq!(before.filament, FilamentMatch::Guess);
        assert!(before.reason.contains("#9"), "{}", before.reason);
        // Load a matching spool: better verdict, reason names it.
        let after = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
        );
        assert_eq!(after.verdict, Verdict::Ready);
        assert_eq!(after.filament, FilamentMatch::Colour);
        assert!(
            after.reason.contains("#1 PLA Basic White"),
            "{}",
            after.reason
        );
        let snap_before = idle_klipper(vec![]);
        let snap_after = idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]);
        assert!(filament_score(&meta, &snap_after) > filament_score(&meta, &snap_before));
        // The preset's own spool loaded: exact.
        let exact = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(9, 800.0)))]),
        );
        assert_eq!(exact.filament, FilamentMatch::Exact);
        assert!(
            filament_score(
                &meta,
                &idle_klipper(vec![klipper_slot(Some(pla_white(9, 800.0)))])
            ) > filament_score(&meta, &snap_after)
        );
    }

    #[test]
    fn nozzle_check_reads_the_loaded_spools_abrasive_flag() {
        // File says plain PLA, but the loaded spool is flagged abrasive (e.g. Glow).
        let meta = make_meta();
        let mut glow = pla_white(1, 800.0);
        glow.abrasive = true;
        let r = check(&meta, &idle_klipper(vec![klipper_slot(Some(glow))]));
        assert_eq!(r.verdict, Verdict::Nozzle);
        // File says PETG-CF, loaded spool's flag was unticked by the user: no block.
        let mut meta = make_meta();
        meta.tools[0].material = Some("PETG-CF".into());
        let mut petg = pla_white(2, 800.0);
        petg.material = Some("PETG".into());
        petg.modifier = Some("CF".into());
        petg.abrasive = false;
        let r = check(&meta, &idle_klipper(vec![klipper_slot(Some(petg))]));
        assert_ne!(r.verdict, Verdict::Nozzle, "{}", r.reason);
    }

    fn sliced_for(printer_id: i64, also_fits: Vec<i64>) -> FileMeta {
        FileMeta {
            sliced_for: Some(crate::domain::SlicedFor {
                printer_id,
                printer_name: "HellV0".into(),
                machine: "Voron 0.1 0.4 nozzle".into(),
                nozzle: Some(0.4),
                also_fits,
                sources: vec![],
                copies: vec![],
                process: None,
                overrides: Default::default(),
                swatch_spool: None,
                slots: Vec::new(),
            }),
            ..make_meta()
        }
    }

    #[test]
    fn a_slice_for_another_printer_is_blocked_unless_it_slices_the_same() {
        let ok = vec![klipper_slot(Some(pla_white(1, 800.0)))];
        // Made for printer 1: printer 1 takes it.
        assert_eq!(
            check(&sliced_for(1, vec![]), &idle_klipper(ok.clone())).verdict,
            Verdict::Ready
        );
        // Made for printer 2 (A), printed on 1 (B) with another profile: blocked.
        let r = check(&sliced_for(2, vec![]), &idle_klipper(ok.clone()));
        assert_eq!(r.verdict, Verdict::Gcode);
        assert_eq!(r.group, SendGroup::Cannot);
        assert!(!r.actions.queue && !r.actions.print_now);
        assert_eq!(
            r.reason,
            "Made for HellV0 with the Voron 0.1 0.4 nozzle profile. V0 has its own profile (bed, speeds, start G-code), so it needs its own slice."
        );
        assert_eq!(r.quick_fix.as_deref(), Some("Re-slice for V0"));
        // The Sim's 250 × 250 slice on a 120 × 120 bed: the reason says where the
        // part is and why that doesn't fit.
        let mut big = sliced_for(2, vec![]);
        big.bed_width = Some(250.0);
        big.bed_depth = Some(250.0);
        big.part = Some(crate::domain::PartBounds {
            min_x: 95.0,
            min_y: 100.0,
            max_x: 155.0,
            max_y: 150.0,
        });
        let mut small = idle_klipper(ok.clone());
        if let Some(c) = small.caps.as_mut() {
            c.bed_size = Some((120.0, 120.0));
        }
        let r = check(&big, &small);
        assert_eq!(
            r.reason,
            "Made for HellV0 on a 250 × 250 bed with the Voron 0.1 0.4 nozzle profile. The part is placed around X125 Y125, which is off V0's 120 × 120 bed."
        );
        // Offline B: still blocked, never queued to wait for it.
        let mut off = idle_klipper(ok.clone());
        off.status = Some(make_status(PrinterState::Offline));
        let r = check(&sliced_for(2, vec![]), &off);
        assert_eq!((r.verdict, r.actions.queue), (Verdict::Gcode, false));
        // B slices with the same machine preset: allowed.
        assert_eq!(
            check(&sliced_for(2, vec![1]), &idle_klipper(ok)).verdict,
            Verdict::Ready
        );
    }

    #[test]
    fn bambu_and_klipper_files_never_cross() {
        let ok = vec![klipper_slot(Some(pla_white(1, 800.0)))];
        let bambu_3mf = FileMeta {
            format: "3mf".into(),
            printer_model_id: Some("N2S".into()),
            plates: vec![crate::domain::PlateSummary {
                index: 1,
                ..Default::default()
            }],
            ..make_meta()
        };
        let r = check(&bambu_3mf, &idle_klipper(ok));
        assert_eq!(r.verdict, Verdict::Gcode);
        assert!(r.reason.contains("Bambu Lab"), "{}", r.reason);
        // A plain G-code on a Bambu: refused by the Bambu file check.
        let mut a1 = idle_klipper(vec![]);
        a1.printer.firmware = FirmwareKind::Bambu;
        a1.printer.serial_number = Some("03900000000".into());
        assert_ne!(check(&make_meta(), &a1).verdict, Verdict::Ready);
    }

    #[test]
    fn a_file_calling_a_macro_the_printer_lacks_is_blocked() {
        let ok = vec![klipper_slot(Some(pla_white(1, 800.0)))];
        let file = FileMeta {
            commands: vec![
                "PRINT_START".into(),
                "SET_VELOCITY_LIMIT".into(),
                "PRINT_END".into(),
            ],
            ..make_meta()
        };
        // The Sim's macros (read from its Moonraker): START_PRINT / END_PRINT.
        let mut sim = idle_klipper(ok.clone());
        sim.printer.name = "6dab73578040".into();
        if let Some(c) = sim.caps.as_mut() {
            c.macros = vec!["START_PRINT".into(), "END_PRINT".into(), "M600".into()];
        }
        let r = check(&file, &sim);
        assert_eq!(r.verdict, Verdict::Macros);
        assert_eq!((r.group, r.actions.queue), (SendGroup::Cannot, false));
        assert!(r.reason.starts_with("Its start/end G-code calls PRINT_START and PRINT_END, but 6dab73578040 names them START_PRINT and END_PRINT."), "{}", r.reason);
        // HellV0's macros: PRINT_START / PRINT_END.
        let mut v0 = idle_klipper(ok.clone());
        if let Some(c) = v0.caps.as_mut() {
            c.macros = vec!["PRINT_START".into(), "PRINT_END".into()];
        }
        assert_eq!(check(&file, &v0).verdict, Verdict::Ready);
        // Macros not read yet: nothing to check against.
        assert_eq!(check(&file, &idle_klipper(ok)).verdict, Verdict::Ready);
    }

    #[test]
    fn print_without_a_spool_only_when_spools_are_the_only_blocker() {
        let meta = make_meta();
        // Nothing loaded / another material: offered.
        let r = check(&meta, &idle_klipper(vec![klipper_slot(None)]));
        assert_eq!(
            (r.verdict.clone(), r.without_spool),
            (Verdict::NoSpool, true)
        );
        let mut petg = make_meta();
        petg.tools[0].material = Some("PETG".into());
        let r = check(
            &petg,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
        );
        assert_eq!(
            (r.verdict.clone(), r.without_spool),
            (Verdict::Material, true)
        );
        // Ready: nothing to offer.
        let r = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
        );
        assert_eq!(
            (r.verdict.clone(), r.without_spool),
            (Verdict::Ready, false)
        );
        // A hard blocker behind the spool: never.
        let mut plate = idle_klipper(vec![klipper_slot(None)]);
        plate.printer.plate_clear = false;
        assert!(!check(&meta, &plate).without_spool);
        let mut busy = idle_klipper(vec![klipper_slot(None)]);
        busy.status = Some(make_status(PrinterState::Printing));
        assert!(!check(&meta, &busy).without_spool);
        let mut off = idle_klipper(vec![klipper_slot(None)]);
        off.status = Some(make_status(PrinterState::Offline));
        assert!(!check(&meta, &off).without_spool);
        let mut big = make_meta();
        big.bed_width = Some(300.0);
        big.bed_depth = Some(300.0);
        assert!(!check(&big, &idle_klipper(vec![klipper_slot(None)])).without_spool);
        // Tracking Off has no spool verdicts, so nothing to offer.
        let mut offmode = idle_klipper(vec![klipper_slot(None)]);
        offmode.mode = FilamentMode::Off;
        assert!(!check(&meta, &offmode).without_spool);
    }

    #[test]
    fn no_spool_only_when_nothing_is_loaded() {
        let meta = make_meta();
        let r = check(&meta, &idle_klipper(vec![klipper_slot(None)]));
        assert_eq!(r.verdict, Verdict::NoSpool);
        assert_eq!(r.filament, FilamentMatch::Empty);
        assert_eq!(r.quick_fix.as_deref(), Some("Load spool"));
        let r = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
        );
        assert_eq!(r.verdict, Verdict::Ready);
    }

    #[test]
    fn loaded_spool_of_another_material_is_a_material_verdict() {
        let mut meta = make_meta();
        meta.tools[0].material = Some("PETG".into());
        let r = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
        );
        assert_eq!(r.verdict, Verdict::Material);
        assert_eq!(r.filament, FilamentMatch::Mismatch);
        assert!(
            r.reason.contains("PETG") && r.reason.contains("#1"),
            "{}",
            r.reason
        );
    }

    #[test]
    /// MK4-emu, 2026-12-06: Foreman had a PLA spool assigned, the printer itself
    /// reported `---` and stopped the print at start with dialog 13805.
    fn printers_own_filament_report_warns_without_blocking() {
        let meta = make_meta(); // PLA
        let with = |m: Option<&str>| {
            let mut snap = idle_klipper(vec![klipper_slot(Some(pla_white(1, 900.0)))]);
            if let Some(s) = snap.status.as_mut() {
                s.printer_material = m.map(str::to_owned);
            }
            check(&meta, &snap)
        };
        let none = with(Some(""));
        assert_eq!(none.verdict, Verdict::Ready);
        assert!(none.actions.print_now);
        assert!(
            none.reason
                .ends_with("⚠ printer reports no filament loaded (file wants PLA): it asks on its screen at start"),
            "{}",
            none.reason
        );
        let petg = with(Some("PETG"));
        assert!(
            petg.reason
                .contains("⚠ printer reports PETG loaded (file wants PLA)"),
            "{}",
            petg.reason
        );
        // Matching (any case) or not reported: no note.
        assert!(!with(Some("pla")).reason.contains('⚠'));
        assert!(!with(None).reason.contains('⚠'));
        // A file that names no material: nothing to compare.
        let mut plain = make_meta();
        plain.tools[0].material = None;
        let mut snap = idle_klipper(vec![]);
        if let Some(s) = snap.status.as_mut() {
            s.printer_material = Some(String::new());
        }
        assert_eq!(printer_filament_note(&plain, &snap), None);
    }

    #[test]
    fn wrong_filament_context_names_file_spool_and_printer() {
        let mut snap = idle_klipper(vec![klipper_slot(Some(pla_white(1, 900.0)))]);
        if let Some(s) = snap.status.as_mut() {
            s.printer_material = Some(String::new());
        }
        let meta = make_meta(); // PLA #FFFFFF
        let line = wrong_filament_context(Some("Foreman_mk4_tiny.gcode"), Some(&meta), &snap);
        let spool = snap
            .spool_for(0)
            .map(|s| (s.id, s.name.clone()))
            .expect("spool");
        assert_eq!(
            line,
            format!(
                "Foreman_mk4_tiny.gcode wants PLA #FFFFFF · Foreman has spool #{} {} (PLA #FAFAFA) on tool 0 · the printer reports no filament loaded",
                spool.0, spool.1
            )
        );
        // Nothing known: still one readable line.
        let bare = idle_klipper(vec![]);
        assert_eq!(
            wrong_filament_context(None, None, &bare),
            "The file names no filament · Foreman has no spool assigned on tool 0 · the printer doesn't say what is loaded"
        );
    }

    #[test]
    fn loaded_spool_colour_differs_and_low_remaining() {
        let mut meta = make_meta();
        meta.tools[0].colour = Some("#000000".into());
        let r = check(
            &meta,
            &idle_klipper(vec![klipper_slot(Some(pla_white(1, 30.0)))]),
        );
        // Not enough on the spool is a block (doc 11), not a note on a Ready printer.
        assert_eq!(r.verdict, Verdict::NotEnough);
        assert_eq!(r.filament, FilamentMatch::Material);
        assert_eq!(r.reason, "not enough filament: 30 g left, needs 50 g");
        assert_eq!(r.quick_fix.as_deref(), Some("Load a fuller spool"));
        assert!(!r.actions.print_now && r.actions.queue);

        // A plain G-code header gives only a length: 4000 mm of PLA is 11.9 g.
        meta.tools[0].grams = None;
        meta.tools[0].mm = Some(4000.0);
        let with = |grams: f64| {
            check(
                &meta,
                &idle_klipper(vec![klipper_slot(Some(pla_white(1, grams)))]),
            )
        };
        assert_eq!(with(11.0).verdict, Verdict::NotEnough);
        assert_eq!(with(13.0).verdict, Verdict::Ready);
    }

    #[test]
    fn a_spool_that_might_not_hold_enough_warns_and_stays_ready() {
        let mut sp = pla_white(1, 50.0);
        sp.remaining_min = Some(40.0);
        sp.remaining_max = Some(60.0);
        let r = check(&make_meta(), &idle_klipper(vec![klipper_slot(Some(sp))]));
        assert_eq!(r.verdict, Verdict::Ready);
        assert!(
            r.reason
                .contains("might not be enough - reweigh to be sure"),
            "{}",
            r.reason
        );
        assert!(r.actions.print_now);
    }

    fn off(mut snap: PrinterSnapshot) -> PrinterSnapshot {
        snap.mode = FilamentMode::Off;
        snap
    }

    #[test]
    fn tracking_off_never_produces_a_spool_verdict_or_mentions_a_spool() {
        let mut petg = make_meta();
        petg.tools[0].material = Some("PETG".into());
        petg.tools[0].spool_id = Some(9);
        let mut low = make_meta();
        low.tools[0].grams = Some(5000.0);
        let mut tray_pla = make_status(PrinterState::Idle);
        tray_pla.ams_trays = vec![AmsTray {
            slot: 0,
            color: None,
            material: Some("PLA".into()),
            remaining: None,
        }];
        let cases = [
            (
                petg.clone(),
                idle_klipper(vec![klipper_slot(Some(pla_white(1, 800.0)))]),
            ),
            (make_meta(), idle_klipper(vec![klipper_slot(None)])),
            (petg.clone(), idle_klipper(vec![])),
            (
                low,
                idle_klipper(vec![klipper_slot(Some(pla_white(1, 30.0)))]),
            ),
            (
                petg.clone(),
                PrinterSnapshot {
                    status: Some(tray_pla),
                    ..idle_klipper(vec![])
                },
            ),
        ];
        for (meta, snap) in cases {
            let full = check(&meta, &snap);
            let r = check(&meta, &off(snap.clone()));
            assert_eq!(
                r.verdict,
                Verdict::Ready,
                "full was {:?}: {}",
                full.verdict,
                r.reason
            );
            assert!(FilamentMode::Off.policy().verdicts.contains(&r.verdict));
            assert_eq!(r.filament, FilamentMatch::Unknown);
            assert_eq!(r.quick_fix, None);
            assert!(!r.reason.to_lowercase().contains("spool"), "{}", r.reason);
            assert_eq!(filament_score(&meta, &off(snap)), 0);
        }
    }

    #[test]
    fn tracking_off_still_blocks_abrasive_files_from_file_metadata() {
        let mut cf = make_meta();
        cf.tools[0].material = Some("PETG-CF".into());
        // A spool flagged non-abrasive no longer counts: the file decides.
        let mut petg = pla_white(2, 800.0);
        petg.material = Some("PETG".into());
        petg.abrasive = false;
        let snap = off(idle_klipper(vec![klipper_slot(Some(petg))]));
        assert_eq!(check(&cf, &snap).verdict, Verdict::Nozzle);
        let mut hardened = snap;
        hardened.printer.hardened_nozzle = true;
        assert_eq!(check(&cf, &hardened).verdict, Verdict::Ready);
    }
}
