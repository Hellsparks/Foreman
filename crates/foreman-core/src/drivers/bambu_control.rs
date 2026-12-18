//! Bambu LAN control by proof (docs/12).
//!
//! Foreman controls a Bambu printer over LAN only when that is proven to work:
//! the firmware is below Bambu's "Authorization Control" cutoff for the printer's
//! series (A-series 01.05.00.00, P-series 01.08.02.00), or the owner ticked
//! "LAN Developer Mode" on the printer. Anything else stays watch-only.
//!
//! This module is pure (no I/O): the decision, and the MQTT command payloads.
//! Every command is cited against OpenBambuAPI `mqtt.md`
//! (github.com/Doridian/OpenBambuAPI/blob/main/mqtt.md).

use serde_json::{json, Value};

use super::bambu::model_from_serial;
use crate::{
    domain::{FileMeta, ToolUsage},
    driver::{AmsSlotSetting, PrinterCommand, StartOptions},
    error::AppError,
    events::AmsTray,
};

// ---------------------------------------------------------------------------
// Capability by proof
// ---------------------------------------------------------------------------

/// A Bambu printer series, as far as the authorization cutoff is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Series {
    /// A1, A1 mini.
    A,
    /// P1P, P1S.
    P,
    /// X1 family: no cutoff Foreman has verified, so Developer Mode only.
    X,
    /// Serial not recognised: Developer Mode only.
    Unknown,
}

/// Series from the serial number's model prefix (see [`model_from_serial`]).
pub fn series_of(serial: &str) -> Series {
    match model_from_serial(serial) {
        Some("A1" | "A1 Mini") => Series::A,
        Some("P1P" | "P1S") => Series::P,
        Some(_) => Series::X,
        None => Series::Unknown,
    }
}

/// First firmware version with Authorization Control: control commands over LAN are
/// refused from here on unless the printer is in LAN Developer Mode. Bambu wiki
/// "Authorization control" announcement: A series 01.05.00.00, P series 01.08.02.00.
pub fn cutoff(series: Series) -> Option<[u32; 4]> {
    match series {
        Series::A => Some([1, 5, 0, 0]),
        Series::P => Some([1, 8, 2, 0]),
        Series::X | Series::Unknown => None,
    }
}

/// `01.04.00.00` → `[1, 4, 0, 0]` (missing parts are 0; anything else is None).
pub fn parse_version(v: &str) -> Option<[u32; 4]> {
    let mut out = [0u32; 4];
    let mut n = 0;
    for part in v.trim().split('.') {
        *out.get_mut(n)? = part.parse().ok()?;
        n += 1;
    }
    (n > 0).then_some(out)
}

/// Why LAN control is allowed on a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlBasis {
    /// Firmware is below the series' authorization cutoff.
    BelowCutoff,
    /// The owner ticked "LAN Developer Mode".
    DeveloperMode,
}

/// Can Foreman control this printer over LAN? `Ok` carries the proof; `Err` the
/// reason it can only be watched. `firmware` is what the printer last reported.
pub fn lan_control(
    serial: Option<&str>,
    firmware: Option<&str>,
    developer_mode: bool,
) -> Result<ControlBasis, &'static str> {
    if developer_mode {
        return Ok(ControlBasis::DeveloperMode);
    }
    let series = series_of(serial.unwrap_or(""));
    let Some(cut) = cutoff(series) else {
        return Err(NEEDS_DEVELOPER_MODE);
    };
    let Some(v) = firmware.and_then(parse_version) else {
        return Err(FIRMWARE_UNKNOWN);
    };
    if v < cut {
        Ok(ControlBasis::BelowCutoff)
    } else {
        Err(NEEDS_DEVELOPER_MODE)
    }
}

/// Reason shown when the firmware needs LAN Developer Mode for control.
pub const NEEDS_DEVELOPER_MODE: &str =
    "Watch only: this firmware needs LAN Developer Mode for control";
/// Reason shown until the printer has reported its firmware version.
pub const FIRMWARE_UNKNOWN: &str = "Watch only: firmware version not known yet";

/// The `ota` module's version from a `get_version` answer
/// (`{"info": {"command": "get_version", "module": [{"name": "ota", "sw_ver": …}]}}`,
/// OpenBambuAPI `info.get_version`).
pub fn firmware_from_version_report(info: &Value) -> Option<String> {
    info.get("module")?
        .as_array()?
        .iter()
        .find(|m| m.get("name").and_then(Value::as_str) == Some("ota"))?
        .get("sw_ver")?
        .as_str()
        .map(str::to_owned)
}

// ---------------------------------------------------------------------------
// Commands (OpenBambuAPI mqtt.md)
// ---------------------------------------------------------------------------

/// `pushing.pushall`: ask for the full status (mqtt.md "pushing.pushall").
pub fn pushall() -> Value {
    json!({"pushing": {"sequence_id": "0", "command": "pushall", "version": 1, "push_target": 1}})
}

/// `info.get_version` (mqtt.md "info.get_version").
pub fn get_version() -> Value {
    json!({"info": {"sequence_id": "0", "command": "get_version"}})
}

/// `print.pause` / `print.resume` / `print.stop` (mqtt.md; `param` is always empty;
/// the doc says to send them with QoS 1).
pub fn print_control(command: &str) -> Result<Value, AppError> {
    match command {
        "pause" | "resume" | "stop" => {
            Ok(json!({"print": {"sequence_id": "0", "command": command, "param": ""}}))
        }
        other => Err(AppError::InvalidInput(format!(
            "not a print control command: {other}"
        ))),
    }
}

/// `print.print_speed`: 1 silent, 2 standard, 3 sport, 4 ludicrous (mqtt.md
/// "print.print_speed"; `param` is the level as a string).
pub fn print_speed(level: u8) -> Result<Value, AppError> {
    if !(1..=4).contains(&level) {
        return Err(AppError::InvalidInput(format!(
            "speed level {level} is not 1-4 (silent, standard, sport, ludicrous)"
        )));
    }
    Ok(json!({"print": {"sequence_id": "0", "command": "print_speed", "param": level.to_string()}}))
}

/// `system.ledctrl` (mqtt.md "system.ledctrl"): `chamber_light` or `work_light`, mode
/// `on` / `off`. The doc says the flashing fields must be present always.
pub fn led(node: &str, on: bool) -> Result<Value, AppError> {
    if !matches!(node, "chamber_light" | "work_light") {
        return Err(AppError::InvalidInput(format!("unknown light: {node}")));
    }
    Ok(json!({"system": {
        "sequence_id": "0", "command": "ledctrl", "led_node": node,
        "led_mode": if on { "on" } else { "off" },
        // A steady on/off, as ha-bambulab sends it (commands.py CHAMBER_LIGHT_ON/OFF).
        // `loop_times: 1, interval_time: 1000` was answered "success" by the A1 but the
        // light did not change (owner test 2026-12-18).
        "led_on_time": 500, "led_off_time": 500, "loop_times": 0, "interval_time": 0
    }}))
}

/// `print.gcode_line` (mqtt.md "print.gcode_line"): raw G-code, `\n` for several lines.
/// The printer answers with the basic report structure only: there is no reply text.
pub fn gcode_line(gcode: &str) -> Result<Value, AppError> {
    let g = gcode.trim();
    if g.is_empty() {
        return Err(AppError::InvalidInput("empty G-code".into()));
    }
    Ok(json!({"print": {"sequence_id": "0", "command": "gcode_line", "param": format!("{g}\n")}}))
}

/// `print.ams_filament_setting` (mqtt.md "print.ams_filament_setting", fields as
/// ha-bambulab sends them): `tray_id` is the tray within its AMS, `tray_color` is
/// `RRGGBBAA` with alpha `FF`. Only the four-tray AMS units (slots 0-15); `slot_id`
/// is for the external spool alone, which Foreman never writes.
pub fn ams_filament_setting(s: &AmsSlotSetting) -> Result<Value, AppError> {
    if s.slot >= 16 {
        return Err(AppError::InvalidInput(format!(
            "slot {} is not an AMS tray Foreman can set",
            s.slot
        )));
    }
    Ok(json!({"print": {
        "sequence_id": "0",
        "command": "ams_filament_setting",
        "ams_id": s.slot / 4,
        "tray_id": s.slot % 4,
        "tray_info_idx": s.tray_info_idx,
        "tray_color": format!("{}FF", s.color.to_ascii_uppercase()),
        "nozzle_temp_min": s.nozzle_temp_min,
        "nozzle_temp_max": s.nozzle_temp_max,
        "tray_type": s.tray_type,
    }}))
}

/// What one [`PrinterCommand`] becomes on the wire: payloads for `device/<serial>/request`,
/// each with whether it goes at QoS 1 (print control, as the doc says). Movement,
/// temperatures and fans are `gcode_line` (the doc's way to send G-code); the rest are
/// the dedicated commands above. The server refuses movement while a print runs.
pub fn payloads_for(
    cmd: &PrinterCommand,
    light_node: &str,
) -> Result<Vec<(Value, bool)>, AppError> {
    let one = |v: Value| Ok(vec![(v, false)]);
    let g = |s: String| gcode_line(&s).map(|v| vec![(v, false)]);
    let range = |name: &str, v: f64, lo: f64, hi: f64| {
        if v.is_finite() && (lo..=hi).contains(&v) {
            Ok(())
        } else {
            Err(AppError::InvalidInput(format!(
                "{name} {v} is outside {lo}..{hi}"
            )))
        }
    };
    match cmd {
        PrinterCommand::Pause => Ok(vec![(print_control("pause")?, true)]),
        PrinterCommand::Resume => Ok(vec![(print_control("resume")?, true)]),
        PrinterCommand::Cancel => Ok(vec![(print_control("stop")?, true)]),
        PrinterCommand::SetNozzleTemp { target } => {
            range("nozzle temperature", *target, 0.0, 300.0)?;
            g(format!("M104 S{:.0}", target))
        }
        // Bambu Studio's X2D / H2D end G-code: `M104 S0 T0`, `M104 S0 T1`.
        PrinterCommand::SetToolTemp { tool, target } => {
            if *tool > 1 {
                return Err(AppError::InvalidInput(format!("no nozzle {tool}")));
            }
            range("nozzle temperature", *target, 0.0, 350.0)?;
            g(format!("M104 S{:.0} T{tool}", target))
        }
        // M141 sets the heater; M145 picks the air duct: P1 heating (closed), P0
        // cooling. Above 40 °C the duct closes first (ha-bambulab `utils.py`,
        // Bambu Studio's end G-code turns it back with `M141 S0` + `M145 P0`).
        PrinterCommand::SetChamberTemp { target } => {
            range("chamber temperature", *target, 0.0, 65.0)?;
            if *target > 40.0 {
                g(format!("M145 P1\nM141 S{:.0}", target))
            } else {
                g(format!("M141 S{:.0}\nM145 P0", target))
            }
        }
        PrinterCommand::SetBedTemp { target } => {
            range("bed temperature", *target, 0.0, 120.0)?;
            g(format!("M140 S{:.0}", target))
        }
        PrinterCommand::Home { axes } => {
            let mut letters = String::new();
            for a in axes {
                let a = a.trim().to_ascii_uppercase();
                if !matches!(a.as_str(), "X" | "Y" | "Z") {
                    return Err(AppError::InvalidInput(format!("unknown axis {a:?}")));
                }
                letters.push_str(&format!(" {a}"));
            }
            g(format!("G28{letters}"))
        }
        PrinterCommand::Jog { x, y, z, speed } => {
            let mut line = String::from("G1");
            for (axis, v) in [("X", x), ("Y", y), ("Z", z)] {
                if let Some(v) = v {
                    range(&format!("jog {axis}"), *v, -256.0, 256.0)?;
                    line.push_str(&format!(" {axis}{v:.2}"));
                }
            }
            if line == "G1" {
                return Err(AppError::InvalidInput("jog needs an axis".into()));
            }
            let f = speed.unwrap_or(3000.0);
            range("jog speed", f, 60.0, 12000.0)?;
            g(format!("G91\n{line} F{f:.0}\nG90"))
        }
        PrinterCommand::MotorsOff => g("M84".into()),
        PrinterCommand::Extrude { length, speed } => {
            range("extrude length", *length, -100.0, 100.0)?;
            range("extrude speed", *speed, 30.0, 600.0)?;
            g(format!("M83\nG1 E{length:.1} F{speed:.0}\nM82"))
        }
        PrinterCommand::SetLight {
            brightness, node, ..
        } => one(led(
            node.as_deref().unwrap_or(light_node),
            *brightness > 0.0,
        )?),
        PrinterCommand::Gcode { command } => g(command.clone()),
        PrinterCommand::SetSpeedLevel { level } => one(print_speed(*level)?),
        PrinterCommand::SetFan { fan, percent } => {
            let p = match fan.as_str() {
                "part" => 1,
                "aux" => 2,
                "chamber" => 3,
                other => {
                    return Err(AppError::InvalidInput(format!(
                        "unknown fan {other:?} (part, aux or chamber)"
                    )))
                }
            };
            if *percent > 100 {
                return Err(AppError::InvalidInput("fan speed is 0-100 %".into()));
            }
            g(format!("M106 P{p} S{}", u32::from(*percent) * 255 / 100))
        }
        PrinterCommand::EmergencyStop => Err(AppError::NotImplemented(
            "a Bambu has no emergency stop over LAN: use Stop".into(),
        )),
        PrinterCommand::BabyStep { .. } | PrinterCommand::Macro { .. } => Err(
            AppError::NotImplemented("a Bambu has no babystep or macros".into()),
        ),
        PrinterCommand::DialogAction { .. } => Err(AppError::NotImplemented(
            "screen dialogs are answered through Foreman Connect (Prusa)".into(),
        )),
    }
}

/// `print.project_file` (mqtt.md "print.project_file"): start a sliced plate that is on
/// the printer's SD card. `url` is the file's place as the printer sees it; `param` is
/// the plate's G-code inside the 3MF. `bed_type` is always `auto` for local prints
/// (the doc). The doc spells the levelling key `bed_levelling`; ha-bambulab writes
/// `bed_leveling`, which the A1 accepted, so only that one is sent. `md5` is the
/// file's real MD5 and `ams_mapping2` repeats `ams_mapping` as `{ams_id, slot_id}`:
/// both were in the cloud's own echo and in the A1 start that worked (2026-12-11).
pub fn project_file(
    url: &str,
    subtask_name: &str,
    md5: &str,
    opts: &StartOptions,
    mapping: &Mapping,
) -> Value {
    let mut v = json!({"print": {
        "sequence_id": "0",
        "command": "project_file",
        "param": format!("Metadata/plate_{}.gcode", opts.plate.unwrap_or(1)),
        "project_id": "0", "profile_id": "0", "task_id": "0", "subtask_id": "0",
        "subtask_name": subtask_name,
        "file": "", "url": url, "md5": md5.to_ascii_uppercase(),
        "timelapse": opts.timelapse,
        "bed_type": "auto",
        "bed_leveling": opts.bed_levelling,
        "flow_cali": opts.flow_cali,
        "vibration_cali": false,
        "layer_inspect": false,
        "use_ams": mapping.use_ams,
    }});
    v["print"]["ams_mapping"] = json!(mapping.array);
    v["print"]["ams_mapping2"] = mapping
        .array2
        .iter()
        .map(|(ams_id, slot_id)| json!({"ams_id": ams_id, "slot_id": slot_id}))
        .collect::<Vec<_>>()
        .into();
    v
}

/// `gcode_state` values that show the printer took a job.
pub fn job_started(gcode_state: Option<&str>) -> bool {
    matches!(gcode_state, Some("PREPARE" | "SLICING" | "RUNNING"))
}

/// The printer's answer to one request. The report topic echoes the command with the
/// same `sequence_id` and adds `result` and (not always) `reason`
/// (OpenBambuAPI mqtt.md, "Report structure").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdReply {
    pub kind: String,
    pub command: String,
    pub sequence_id: String,
    pub result: String,
    pub reason: String,
}

impl CmdReply {
    /// `Some(text)` when the printer did not accept the command. `result` is case
    /// insensitive; `success` is the only acceptance.
    pub fn refusal(&self) -> Option<String> {
        if self.result.eq_ignore_ascii_case("success") {
            return None;
        }
        let why = match (
            self.reason.is_empty(),
            self.reason.eq_ignore_ascii_case("success"),
        ) {
            (false, false) => self.reason.clone(),
            _ => self.result.clone(),
        };
        Some(format!("the printer refused {}: {why}", self.command))
    }
}

/// An echoed command with a `result`, from a report payload (`{"print": {...}}`).
/// Status pushes carry a `command` and `sequence_id` too but no `result`: not replies.
pub fn parse_reply(payload: &Value) -> Option<CmdReply> {
    let (kind, body) = payload
        .as_object()?
        .iter()
        .find(|(_, v)| v.get("command").is_some() && v.get("result").is_some())?;
    let text = |k: &str| match body.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    };
    Some(CmdReply {
        kind: kind.clone(),
        command: text("command"),
        sequence_id: text("sequence_id"),
        result: text("result"),
        reason: text("reason"),
    })
}

/// Give a request its own `sequence_id` (a string, "incremented by 1 on each command",
/// mqtt.md) so its reply can be told apart. Returns the id, or `None` when the payload
/// has no command object.
pub fn stamp_sequence(payload: &mut Value, seq: u64) -> Option<String> {
    let id = seq.to_string();
    let (_, body) = payload
        .as_object_mut()?
        .iter_mut()
        .find(|(_, v)| v.get("command").is_some())?;
    body.as_object_mut()?
        .insert("sequence_id".into(), Value::String(id.clone()));
    Some(id)
}

/// Why a start must not be published now: only an IDLE or FINISH printer (or a FAILED
/// one with no HMS error, the resting state after a cancel) takes a `project_file`,
/// and never while an HMS error or prompt is pending. `None` = go ahead.
pub fn start_blocker(gcode_state: Option<&str>, hms_pending: usize) -> Option<String> {
    match gcode_state {
        None => Some("the printer has not reported its state yet".into()),
        Some(s) if !matches!(s, "IDLE" | "FINISH" | "FAILED") => {
            Some(format!("the printer is busy (gcode_state {s})"))
        }
        Some(_) if hms_pending > 0 => Some(format!(
            "the printer has {hms_pending} HMS error(s) or prompt(s) pending"
        )),
        Some(_) => None,
    }
}

// ---------------------------------------------------------------------------
// Files: what a Bambu can print
// ---------------------------------------------------------------------------

/// The printer model a sliced file is for: Bambu's `printer_model_id` code when the
/// slicer wrote one (A1 files write it empty), else the slicer's printer name.
pub fn file_model(
    printer_model_id: Option<&str>,
    printer_model: Option<&str>,
) -> Option<&'static str> {
    let by_id = match printer_model_id.map(str::trim).unwrap_or("") {
        "N2S" => Some("A1"),
        "N1" => Some("A1 Mini"),
        "C11" => Some("P1P"),
        "C12" => Some("P1S"),
        "BL-P001" => Some("X1 Carbon"),
        "BL-P002" => Some("X1"),
        "C13" => Some("X1E"),
        _ => None,
    };
    if by_id.is_some() {
        return by_id;
    }
    let name = printer_model?.to_ascii_lowercase();
    let n = name.trim().trim_start_matches("bambu lab").trim();
    Some(if n.starts_with("a1 mini") || n.starts_with("a1mini") {
        "A1 Mini"
    } else if n.starts_with("a1") {
        "A1"
    } else if n.starts_with("p1s") {
        "P1S"
    } else if n.starts_with("p1p") {
        "P1P"
    } else if n.starts_with("x1e") {
        "X1E"
    } else if n.starts_with("x1 carbon") || n.starts_with("x1c") {
        "X1 Carbon"
    } else if n.starts_with("x1") {
        "X1"
    } else {
        return None;
    })
}

/// Why this file can't print on a Bambu printer with `serial`, if it can't.
pub fn file_refusal(file: &FileMeta, printer_serial: Option<&str>) -> Option<String> {
    if file.format != "3mf" {
        return Some(
            "Plain G-code isn't supported on Bambu printers yet: slice it as a .gcode.3mf".into(),
        );
    }
    if file.plates.is_empty() {
        return Some("This 3MF has no sliced plate: slice it in Bambu Studio or Orca first".into());
    }
    let want = model_from_serial(printer_serial?)?;
    let have = file_model(
        file.printer_model_id.as_deref(),
        file.printer_model.as_deref(),
    )?;
    (have != want).then(|| format!("Sliced for {have}, this printer is an {want}"))
}

// ---------------------------------------------------------------------------
// AMS slots: which tray feeds which file filament
// ---------------------------------------------------------------------------

/// Slot number of the external spool holder (`vt_tray`, mqtt.md `tray_now`: "254 if
/// external spool").
pub const EXTERNAL_SLOT: u32 = 254;

/// The `ams_mapping` and `use_ams` of a `project_file` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub array: Vec<i32>,
    /// The same as `array`, written as (`ams_id`, `slot_id`) pairs: `ams_mapping2`.
    pub array2: Vec<(i32, i32)>,
    pub use_ams: bool,
}

/// Pick a loaded slot for every filament the plate uses. `chosen` is what the user
/// picked per filament (`tool index → slot`); the rest are matched by material, then
/// by colour, preferring slots no other filament took. A filament nothing loaded can
/// feed fails with the reason.
pub fn match_slots(
    tools: &[ToolUsage],
    trays: &[AmsTray],
    chosen: &[(u32, u32)],
) -> Result<Vec<(u32, u32)>, String> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for t in tools {
        let name = format!(
            "filament {} ({})",
            t.index + 1,
            t.material.as_deref().unwrap_or("?")
        );
        if let Some((_, slot)) = chosen.iter().find(|(i, _)| *i == t.index) {
            if !trays.iter().any(|tr| tr.slot == *slot) {
                return Err(format!("{name}: slot {slot} has nothing loaded"));
            }
            out.push((t.index, *slot));
            continue;
        }
        let want = t.material.as_deref().unwrap_or("");
        let mut best: Option<(bool, f64, u32)> = None;
        for tr in trays {
            // The external holder reports the last filament set for it, loaded or
            // not: unconfirmed, so never a match on its own (only by the user's pick).
            if tr.slot == EXTERNAL_SLOT {
                continue;
            }
            let have = tr.material.as_deref().unwrap_or("");
            if !crate::filament::materials_match(want, have) {
                continue;
            }
            let dist = match (t.colour.as_deref(), tr.color.as_deref()) {
                (Some(a), Some(b)) => crate::filament::hex_distance(a, b).unwrap_or(f64::MAX),
                _ => f64::MAX,
            };
            let taken = out.iter().any(|(_, s)| *s == tr.slot);
            let key = (taken, dist, tr.slot);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
        match best {
            Some((_, _, slot)) => out.push((t.index, slot)),
            None => return Err(format!("{name} isn't loaded")),
        }
    }
    Ok(out)
}

/// `ams_mapping` as Bambu Studio writes it: one entry per filament of the project,
/// indexed by filament number, holding the global tray id (`ams_id * 4 + tray`, 254 for
/// the external spool) or -1 when the plate doesn't use it. The reference's table
/// (mqtt.md "AMS Mapping Configuration") describes a right-aligned array of five;
/// that contradicts its own "array positions are colour indices" and is not used.
/// A plate fed only from the external holder needs no mapping (`use_ams` false).
pub fn build_mapping(assigned: &[(u32, u32)]) -> Mapping {
    let len = assigned
        .iter()
        .map(|(i, _)| *i as usize + 1)
        .max()
        .unwrap_or(0);
    let mut array = vec![-1i32; len];
    for (i, slot) in assigned {
        if let Some(v) = array.get_mut(*i as usize) {
            *v = *slot as i32;
        }
    }
    let use_ams = assigned.iter().any(|(_, s)| *s != EXTERNAL_SLOT);
    if !use_ams {
        // The external-holder form: ha-bambulab's PRINT_PROJECT_FILE_TEMPLATE (commands.py)
        // keeps `use_ams: false` with `ams_mapping: [0]`; the holder is addressed as
        // ams_id 255, slot_id 0 (coordinator.py `_external_spool_filament_setting_ids`,
        // SWITCH_AMS_TEMPLATE in commands.py). Not yet proven on the A1.
        return Mapping {
            array: vec![0],
            array2: vec![(255, 0)],
            use_ams,
        };
    }
    // `ams_mapping2` is `ams_mapping` as {ams_id, slot_id}: the worked A1 start carried
    // `[2]` with `[{ams_id: 0, slot_id: 2}]`. A filament the plate doesn't use (-1) has no
    // cited form; it is written as 255/255 (unproven).
    let array2 = array
        .iter()
        .map(|v| match *v {
            v if v < 0 => (255, 255),
            254 => (255, 0),
            v => (v / 4, v % 4),
        })
        .collect();
    Mapping {
        array,
        array2,
        use_ams,
    }
}

// ---------------------------------------------------------------------------
// HMS / print_error → readable messages
// ---------------------------------------------------------------------------

/// Bambu's index of HMS codes. No official text is bundled: Bambu publishes it
/// without a licence Foreman can use, so a message is its code plus this link.
pub const HMS_INDEX_URL: &str = "https://wiki.bambulab.com/en/hms/error-code";

/// An HMS entry the way Bambu prints it: `0300-0100-0001-0007` (attr, then code).
pub fn hms_code_string(attr: u32, code: u32) -> String {
    format!(
        "{:04X}-{:04X}-{:04X}-{:04X}",
        attr >> 16,
        attr & 0xFFFF,
        code >> 16,
        code & 0xFFFF
    )
}

/// A `print_error` the way Bambu prints it: `0300-400C`.
pub fn print_error_string(code: u64) -> String {
    format!("{:04X}-{:04X}", (code >> 16) & 0xFFFF, code & 0xFFFF)
}

/// Title and body of the Attention item for the printer's active messages.
pub fn message_text(codes: &[String]) -> (String, String) {
    let title = match codes {
        [one] => format!("Printer message {one}"),
        [first, rest @ ..] => format!("Printer message {first} (+{})", rest.len()),
        [] => "Printer message".to_owned(),
    };
    let body = format!(
        "{}\nLook the code up at {HMS_INDEX_URL}. Answer on the printer's own screen: \
         Foreman never answers a printer prompt.",
        codes.join(", ")
    );
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(parse_version("01.04.00.00"), Some([1, 4, 0, 0]));
        assert_eq!(parse_version("01.08.02"), Some([1, 8, 2, 0]));
        assert_eq!(parse_version("bad"), None);
        assert_eq!(parse_version("1.2.3.4.5"), None);
        assert!(parse_version("01.10.00.00") > parse_version("01.09.99.99"));
    }

    #[test]
    fn a_series_is_controllable_below_01_05_only() {
        let a1 = Some("03900000000");
        assert_eq!(
            lan_control(a1, Some("01.04.00.00"), false),
            Ok(ControlBasis::BelowCutoff)
        );
        assert_eq!(
            lan_control(a1, Some("01.04.99.99"), false),
            Ok(ControlBasis::BelowCutoff)
        );
        assert_eq!(
            lan_control(a1, Some("01.05.00.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        assert_eq!(
            lan_control(a1, Some("01.07.02.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        // Developer Mode lifts it.
        assert_eq!(
            lan_control(a1, Some("01.07.02.00"), true),
            Ok(ControlBasis::DeveloperMode)
        );
    }

    #[test]
    fn p_series_cutoff_is_01_08_02() {
        let p1s = Some("01P00000000");
        assert_eq!(
            lan_control(p1s, Some("01.08.01.00"), false),
            Ok(ControlBasis::BelowCutoff)
        );
        assert_eq!(
            lan_control(p1s, Some("01.08.02.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        assert_eq!(
            lan_control(p1s, Some("01.09.00.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        // The same version that is fine on a P1S is already past the A cutoff.
        assert!(lan_control(Some("03900000000"), Some("01.07.00.00"), false).is_err());
    }

    #[test]
    fn unknown_firmware_or_series_is_watch_only() {
        let a1 = Some("03900000000");
        assert_eq!(lan_control(a1, None, false), Err(FIRMWARE_UNKNOWN));
        assert_eq!(lan_control(a1, Some("junk"), false), Err(FIRMWARE_UNKNOWN));
        // X1 and unrecognised serials have no verified cutoff: Developer Mode only.
        assert_eq!(
            lan_control(Some("00M00000000"), Some("01.00.00.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        assert_eq!(
            lan_control(None, Some("01.00.00.00"), false),
            Err(NEEDS_DEVELOPER_MODE)
        );
        assert_eq!(
            lan_control(None, None, true),
            Ok(ControlBasis::DeveloperMode)
        );
    }

    #[test]
    fn firmware_comes_from_the_ota_module() {
        let info = json!({"command": "get_version", "module": [
            {"name": "esp32", "sw_ver": "01.11.33.55"},
            {"name": "ota", "sw_ver": "01.04.00.00"}]});
        assert_eq!(
            firmware_from_version_report(&info).as_deref(),
            Some("01.04.00.00")
        );
        assert_eq!(firmware_from_version_report(&json!({"module": []})), None);
    }

    fn tool(index: u32, material: &str, colour: &str) -> ToolUsage {
        ToolUsage {
            index,
            material: Some(material.into()),
            colour: Some(colour.into()),
            ..Default::default()
        }
    }

    fn tray(slot: u32, material: &str, colour: &str) -> AmsTray {
        AmsTray {
            slot,
            color: Some(colour.into()),
            material: Some(material.into()),
            remaining: None,
        }
    }

    #[test]
    fn slots_match_by_material_then_colour_and_stay_distinct() {
        let trays = [
            tray(0, "PLA", "FF0000"),
            tray(1, "PETG", "00FF00"),
            tray(2, "PLA", "0000FF"),
        ];
        // Blue PLA picks slot 2, not the first PLA tray.
        let m = match_slots(&[tool(0, "PLA", "#0000FF")], &trays, &[]).unwrap();
        assert_eq!(m, vec![(0, 2)]);
        // Two PLA filaments: the second one takes the tray the first left.
        let m = match_slots(
            &[tool(0, "PLA", "#FF0000"), tool(1, "PLA", "#FF0010")],
            &trays,
            &[],
        )
        .unwrap();
        assert_eq!(m, vec![(0, 0), (1, 2)]);
        // Nothing loaded feeds ABS.
        let e = match_slots(&[tool(2, "ABS", "#FFFFFF")], &trays, &[]).unwrap_err();
        assert_eq!(e, "filament 3 (ABS) isn't loaded");
        // The user's pick wins, but must be loaded.
        let m = match_slots(&[tool(0, "PLA", "#FF0000")], &trays, &[(0, 2)]).unwrap();
        assert_eq!(m, vec![(0, 2)]);
        assert!(match_slots(&[tool(0, "PLA", "#FF0000")], &trays, &[(0, 3)]).is_err());
    }

    #[test]
    fn the_external_holder_is_never_matched_on_its_own() {
        // Slot 254 reports grey PLA, an exact colour match, but is unconfirmed.
        let trays = [
            tray(2, "PLA", "C12E1E"),
            tray(EXTERNAL_SLOT, "PLA", "FF0000"),
        ];
        let m = match_slots(&[tool(0, "PLA", "#FF0000")], &trays, &[]).unwrap();
        assert_eq!(m, vec![(0, 2)]);
        // With only the holder reporting, nothing matches.
        let only = [tray(EXTERNAL_SLOT, "PLA", "FF0000")];
        assert!(match_slots(&[tool(0, "PLA", "#FF0000")], &only, &[]).is_err());
        // The user can still pick it.
        let m = match_slots(&[tool(0, "PLA", "#FF0000")], &only, &[(0, EXTERNAL_SLOT)]).unwrap();
        assert_eq!(m, vec![(0, EXTERNAL_SLOT)]);
    }

    #[test]
    fn mapping_is_indexed_by_filament_and_external_has_its_own_form() {
        // Plate 2 of a project uses only filament 4 (index 3), from slot 1.
        let m = build_mapping(&[(3, 1)]);
        assert_eq!(
            m,
            Mapping {
                array: vec![-1, -1, -1, 1],
                array2: vec![(255, 255), (255, 255), (255, 255), (0, 1)],
                use_ams: true
            }
        );
        let m = build_mapping(&[(0, 0), (1, 2)]);
        assert_eq!(m.array, vec![0, 2]);
        assert_eq!(m.array2, vec![(0, 0), (0, 2)]);
        // AMS Lite slot 2 is the one the A1 accepted: [2] / {ams_id 0, slot_id 2}.
        let m = build_mapping(&[(0, 2)]);
        assert_eq!((m.array, m.array2), (vec![2], vec![(0, 2)]));
        // One filament from AMS slot 1..4 (shown 1-based, sent 0-based).
        for slot in 0..4u32 {
            let m = build_mapping(&[(0, slot)]);
            assert_eq!(
                (m.array, m.array2, m.use_ams),
                (vec![slot as i32], vec![(0, slot as i32)], true)
            );
        }
        // A second AMS: global slot 5 is ams 1, slot 1.
        assert_eq!(build_mapping(&[(0, 5)]).array2, vec![(1, 1)]);
        // External holder only: use_ams false, ha-bambulab's [0], holder = ams_id 255.
        let m = build_mapping(&[(0, EXTERNAL_SLOT)]);
        assert_eq!(
            m,
            Mapping {
                array: vec![0],
                array2: vec![(255, 0)],
                use_ams: false
            }
        );
        // Mixed: the external holder is 254 in the array, 255/0 in ams_mapping2.
        let m = build_mapping(&[(0, 1), (1, EXTERNAL_SLOT)]);
        assert_eq!(
            m,
            Mapping {
                array: vec![1, 254],
                array2: vec![(0, 1), (255, 0)],
                use_ams: true
            }
        );
    }

    #[test]
    fn project_file_carries_the_documented_fields() {
        let opts = StartOptions {
            plate: Some(2),
            bed_levelling: true,
            flow_cali: false,
            timelapse: false,
            ..Default::default()
        };
        let v = project_file(
            "ftp:///foreman/a.gcode.3mf",
            "a",
            "3ff628923e7bc1720a6d328ae39ea122",
            &opts,
            &build_mapping(&[(3, 1)]),
        );
        let p = &v["print"];
        assert_eq!(p["command"], "project_file");
        assert_eq!(p["param"], "Metadata/plate_2.gcode");
        assert_eq!(p["url"], "ftp:///foreman/a.gcode.3mf");
        assert_eq!(p["md5"], "3FF628923E7BC1720A6D328AE39EA122");
        assert_eq!(p["bed_type"], "auto");
        assert_eq!(p["ams_mapping"], json!([-1, -1, -1, 1]));
        assert_eq!(p["use_ams"], true);
        assert_eq!(p["bed_leveling"], true);
        assert!(p.get("bed_levelling").is_none());
        assert_eq!(
            (&p["flow_cali"], &p["timelapse"]),
            (&json!(false), &json!(false))
        );
        // No extra calibration rides along with a print.
        assert_eq!(p["vibration_cali"], false);
        // External holder only: use_ams false, ams_mapping [0] as ha-bambulab sends.
        let v = project_file(
            "file:///sdcard/foreman/a.gcode.3mf",
            "a.gcode.3mf",
            "00",
            &opts,
            &build_mapping(&[(0, EXTERNAL_SLOT)]),
        );
        assert_eq!(v["print"]["use_ams"], false);
        assert_eq!(v["print"]["ams_mapping"], json!([0]));
        assert_eq!(
            v["print"]["ams_mapping2"],
            json!([{"ams_id": 255, "slot_id": 0}])
        );
        assert_eq!(v["print"]["subtask_name"], "a.gcode.3mf");
    }

    #[test]
    fn the_payload_that_started_the_a1_is_reproduced_field_for_field() {
        // 2026-12-11 20:28: echoed result=success, then PREPARE -> RUNNING. Only the
        // folder differs from what Foreman sends (/cache there, /foreman/ here).
        let opts = StartOptions {
            plate: Some(1),
            bed_levelling: true,
            flow_cali: false,
            timelapse: false,
            ..Default::default()
        };
        let mut v = project_file(
            "file:///sdcard/cache/knob_foreman_test.gcode.3mf",
            "knob_foreman_test.gcode.3mf",
            "3FF628923E7BC1720A6D328AE39EA122",
            &opts,
            &build_mapping(&[(0, 2)]),
        );
        stamp_sequence(&mut v, 1797020905);
        assert_eq!(
            v,
            json!({"print": {
                "sequence_id": "1797020905", "command": "project_file",
                "param": "Metadata/plate_1.gcode",
                "project_id": "0", "profile_id": "0", "task_id": "0", "subtask_id": "0",
                "subtask_name": "knob_foreman_test.gcode.3mf",
                "file": "", "url": "file:///sdcard/cache/knob_foreman_test.gcode.3mf",
                "md5": "3FF628923E7BC1720A6D328AE39EA122",
                "timelapse": false, "bed_type": "auto", "bed_leveling": true,
                "flow_cali": false, "vibration_cali": false, "layer_inspect": false,
                "use_ams": true, "ams_mapping": [2],
                "ams_mapping2": [{"ams_id": 0, "slot_id": 2}]
            }})
        );
    }

    #[test]
    fn only_preparing_slicing_or_running_means_the_job_started() {
        for s in ["PREPARE", "SLICING", "RUNNING"] {
            assert!(job_started(Some(s)), "{s}");
        }
        for s in ["IDLE", "FINISH", "FAILED", "PAUSE", "CREATED"] {
            assert!(!job_started(Some(s)), "{s}");
        }
        assert!(!job_started(None));
    }

    #[test]
    fn replies_are_parsed_and_refusals_carry_the_reason() {
        let ok = json!({"print": {"command": "project_file", "sequence_id": "7",
            "result": "SUCCESS", "reason": "success"}});
        let r = parse_reply(&ok).expect("a reply");
        assert_eq!(
            (r.command.as_str(), r.sequence_id.as_str()),
            ("project_file", "7")
        );
        assert_eq!(r.refusal(), None);
        let bad = json!({"print": {"command": "project_file", "sequence_id": "8",
            "result": "fail", "reason": "0500-4002"}});
        assert_eq!(
            parse_reply(&bad).and_then(|r| r.refusal()).as_deref(),
            Some("the printer refused project_file: 0500-4002")
        );
        let no_reason =
            json!({"system": {"command": "ledctrl", "sequence_id": 9, "result": "fail"}});
        let r = parse_reply(&no_reason).expect("a reply");
        assert_eq!(r.sequence_id, "9");
        assert_eq!(
            r.refusal().as_deref(),
            Some("the printer refused ledctrl: fail")
        );
        // A status push has a command but no result: not a reply.
        assert!(
            parse_reply(&json!({"print": {"command": "push_status", "sequence_id": "1"}}))
                .is_none()
        );
    }

    #[test]
    fn a_request_gets_its_own_sequence_id() {
        let mut p = project_file(
            "u",
            "n",
            "00",
            &StartOptions::default(),
            &build_mapping(&[]),
        );
        assert_eq!(stamp_sequence(&mut p, 42).as_deref(), Some("42"));
        assert_eq!(p["print"]["sequence_id"], "42");
        assert_eq!(stamp_sequence(&mut json!({}), 1), None);
    }

    #[test]
    fn a_start_to_a_busy_printer_is_refused() {
        assert_eq!(start_blocker(Some("IDLE"), 0), None);
        assert_eq!(start_blocker(Some("FINISH"), 0), None);
        assert_eq!(start_blocker(Some("FAILED"), 0), None);
        for busy in ["RUNNING", "PREPARE", "PAUSE", "SLICING", "CREATED"] {
            assert!(start_blocker(Some(busy), 0).is_some(), "{busy}");
        }
        assert!(start_blocker(None, 0).is_some());
        assert!(start_blocker(Some("IDLE"), 1).is_some());
    }

    #[test]
    fn a_file_for_another_model_or_not_a_3mf_is_refused() {
        let mut f = FileMeta {
            format: "3mf".into(),
            plates: vec![Default::default()],
            printer_model: Some("Bambu Lab A1 mini".into()),
            ..Default::default()
        };
        let a1 = Some("03900000000");
        assert_eq!(
            file_refusal(&f, a1).as_deref(),
            Some("Sliced for A1 Mini, this printer is an A1")
        );
        f.printer_model = Some("Bambu Lab A1".into());
        assert_eq!(file_refusal(&f, a1), None);
        // The id code wins when the slicer wrote one.
        f.printer_model_id = Some("C12".into());
        assert_eq!(
            file_refusal(&f, a1).as_deref(),
            Some("Sliced for P1S, this printer is an A1")
        );
        f.printer_model_id = None;
        f.format = "gcode".into();
        assert!(file_refusal(&f, a1).unwrap().contains("Plain G-code"));
        f.format = "3mf".into();
        f.plates.clear();
        assert!(file_refusal(&f, a1).unwrap().contains("no sliced plate"));
    }

    #[test]
    fn commands_become_the_documented_payloads() {
        let p = |c: PrinterCommand| payloads_for(&c, "chamber_light");
        // Print control goes at QoS 1.
        let v = p(PrinterCommand::Cancel).unwrap();
        assert_eq!(
            (v[0].0["print"]["command"].as_str(), v[0].1),
            (Some("stop"), true)
        );
        assert!(!p(PrinterCommand::SetNozzleTemp { target: 200.0 }).unwrap()[0].1);
        // Temperatures, homing, jog and fans are gcode_line.
        let g = |c: PrinterCommand| {
            p(c).unwrap()[0].0["print"]["param"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            g(PrinterCommand::SetNozzleTemp { target: 215.0 }),
            "M104 S215\n"
        );
        assert_eq!(g(PrinterCommand::SetBedTemp { target: 60.0 }), "M140 S60\n");
        assert_eq!(
            g(PrinterCommand::SetToolTemp {
                tool: 1,
                target: 220.0
            }),
            "M104 S220 T1\n"
        );
        assert!(p(PrinterCommand::SetToolTemp {
            tool: 2,
            target: 200.0
        })
        .is_err());
        assert_eq!(
            g(PrinterCommand::SetChamberTemp { target: 50.0 }),
            "M145 P1\nM141 S50\n"
        );
        assert_eq!(
            g(PrinterCommand::SetChamberTemp { target: 0.0 }),
            "M141 S0\nM145 P0\n"
        );
        assert!(p(PrinterCommand::SetChamberTemp { target: 70.0 }).is_err());
        assert_eq!(g(PrinterCommand::Home { axes: vec![] }), "G28\n");
        assert_eq!(
            g(PrinterCommand::Home {
                axes: vec!["x".into(), "Y".into()]
            }),
            "G28 X Y\n"
        );
        assert_eq!(
            g(PrinterCommand::Jog {
                x: Some(10.0),
                y: None,
                z: Some(-1.0),
                speed: None
            }),
            "G91\nG1 X10.00 Z-1.00 F3000\nG90\n"
        );
        assert_eq!(
            g(PrinterCommand::SetFan {
                fan: "part".into(),
                percent: 50
            }),
            "M106 P1 S127\n"
        );
        assert_eq!(
            g(PrinterCommand::SetFan {
                fan: "aux".into(),
                percent: 100
            }),
            "M106 P2 S255\n"
        );
        // The light goes through ledctrl, on the node the printer reports.
        let l = payloads_for(
            &PrinterCommand::SetLight {
                brightness: 1.0,
                node: None,
                color: None,
            },
            "work_light",
        )
        .unwrap();
        assert_eq!(l[0].0["system"]["led_node"], "work_light");
        assert_eq!(l[0].0["system"]["led_mode"], "on");
        // A named light wins over the printer's main one (X2D: two lights).
        let l = payloads_for(
            &PrinterCommand::SetLight {
                brightness: 0.0,
                node: Some("chamber_light".into()),
                color: None,
            },
            "work_light",
        )
        .unwrap();
        assert_eq!(l[0].0["system"]["led_node"], "chamber_light");
        assert_eq!(l[0].0["system"]["led_mode"], "off");
        assert!(payloads_for(
            &PrinterCommand::SetLight {
                brightness: 1.0,
                node: Some("laser".into()),
                color: None,
            },
            "work_light",
        )
        .is_err());
        // Nonsense is refused before it reaches the printer.
        for bad in [
            PrinterCommand::SetNozzleTemp { target: 900.0 },
            PrinterCommand::SetBedTemp { target: -5.0 },
            PrinterCommand::Home {
                axes: vec!["E".into()],
            },
            PrinterCommand::Jog {
                x: None,
                y: None,
                z: None,
                speed: None,
            },
            PrinterCommand::Jog {
                x: Some(1000.0),
                y: None,
                z: None,
                speed: None,
            },
            PrinterCommand::SetFan {
                fan: "hotend".into(),
                percent: 10,
            },
            PrinterCommand::SetSpeedLevel { level: 9 },
            PrinterCommand::EmergencyStop,
            PrinterCommand::Macro { name: "X".into() },
        ] {
            assert!(p(bad.clone()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn messages_are_a_code_and_a_link() {
        assert_eq!(
            hms_code_string(0x0300_0100, 0x0001_0007),
            "0300-0100-0001-0007"
        );
        assert_eq!(print_error_string(0x0300_400C), "0300-400C");
        let (title, body) =
            message_text(&["0300-0100-0001-0007".into(), "0500-0200-0002-0001".into()]);
        assert_eq!(title, "Printer message 0300-0100-0001-0007 (+1)");
        assert!(body.contains(HMS_INDEX_URL) && body.contains("0500-0200-0002-0001"));
    }

    #[test]
    fn command_payloads_follow_the_reference() {
        assert_eq!(
            print_control("pause").unwrap(),
            json!({"print": {"sequence_id": "0", "command": "pause", "param": ""}})
        );
        assert!(print_control("reboot").is_err());
        assert_eq!(print_speed(3).unwrap()["print"]["param"], "3");
        assert!(print_speed(0).is_err() && print_speed(5).is_err());
        let l = led("chamber_light", false).unwrap();
        assert_eq!(l["system"]["led_mode"], "off");
        assert_eq!(l["system"]["loop_times"], 0);
        assert_eq!(l["system"]["interval_time"], 0);
        assert!(led("lamp", true).is_err());
        assert_eq!(gcode_line("G28").unwrap()["print"]["param"], "G28\n");
        assert!(gcode_line("  ").is_err());
    }
}
