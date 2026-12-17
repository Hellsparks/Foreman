//! Klipper commands a G-code file calls, checked against a printer's macros.
//!
//! A file sliced with another printer's start G-code calls a macro this printer
//! doesn't have (`PRINT_START` on a printer with `START_PRINT`): Klipper answers
//! "Unknown command" and goes on printing without heating or homing. Send blocks
//! such a file with the reason; the slicer offers the printer's own macro.

/// Extended commands Klipper itself knows (no macro needed). A macro with one of
/// these names overrides it, which is fine either way.
const BUILTINS: &[&str] = &[
    "ACCELEROMETER_QUERY",
    "ACTIVATE_EXTRUDER",
    "BED_MESH_CALIBRATE",
    "BED_MESH_CLEAR",
    "BED_MESH_MAP",
    "BED_MESH_OFFSET",
    "BED_MESH_OUTPUT",
    "BED_MESH_PROFILE",
    "BED_SCREWS_ADJUST",
    "BED_TILT_CALIBRATE",
    "CLEAR_PAUSE",
    "DUMP_TMC",
    "EXCLUDE_OBJECT",
    "EXCLUDE_OBJECT_DEFINE",
    "EXCLUDE_OBJECT_END",
    "EXCLUDE_OBJECT_START",
    "FIRMWARE_RESTART",
    "FORCE_MOVE",
    "GET_POSITION",
    "HELP",
    "MANUAL_PROBE",
    "PROBE",
    "PROBE_CALIBRATE",
    "QUAD_GANTRY_LEVEL",
    "QUERY_ENDSTOPS",
    "QUERY_FILAMENT_SENSOR",
    "QUERY_PROBE",
    "RESPOND",
    "RESTART",
    "RESTORE_GCODE_STATE",
    "SAVE_CONFIG",
    "SAVE_GCODE_STATE",
    "SAVE_VARIABLE",
    "SCREWS_TILT_CALCULATE",
    "SDCARD_PRINT_FILE",
    "SDCARD_RESET_FILE",
    "SET_DISPLAY_TEXT",
    "SET_EXTRUDER_ROTATION_DISTANCE",
    "SET_FAN_SPEED",
    "SET_FILAMENT_SENSOR",
    "SET_GCODE_OFFSET",
    "SET_GCODE_VARIABLE",
    "SET_HEATER_TEMPERATURE",
    "SET_IDLE_TIMEOUT",
    "SET_INPUT_SHAPER",
    "SET_KINEMATIC_POSITION",
    "SET_LED",
    "SET_PIN",
    "SET_PRESSURE_ADVANCE",
    "SET_PRINT_STATS_INFO",
    "SET_RETRACTION",
    "SET_SERVO",
    "SET_SKEW",
    "SET_STEPPER_ENABLE",
    "SET_TMC_CURRENT",
    "SET_TMC_FIELD",
    "SET_VELOCITY_LIMIT",
    "STATUS",
    "SYNC_EXTRUDER_MOTION",
    "TEMPERATURE_WAIT",
    "TUNING_TOWER",
    "TURN_OFF_HEATERS",
    "UPDATE_DELAYED_GCODE",
    "Z_TILT_ADJUST",
    "M73",
];

/// The extended command a G-code line calls (`PRINT_START EXTRUDER=220` →
/// `PRINT_START`), or None for a comment, a G/M/T code or anything else.
pub fn command_of(line: &str) -> Option<String> {
    let code = line.split(';').next().unwrap_or("").trim();
    let word = code.split_whitespace().next()?;
    let up = word.to_ascii_uppercase();
    let mut chars = up.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() && first != '_' {
        return None;
    }
    // G1, M104, T0, N10: a letter and a number.
    let rest: String = chars.collect();
    if "GMTN".contains(first)
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    if up.len() < 3 || !up.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    // A macro name has an underscore or is all letters (CANCEL_PRINT, PAUSE).
    Some(up)
}

/// Commands a file calls that `macros` (the printer's `gcode_macro` names) and
/// Klipper's own commands don't cover. Names starting with `_` are left alone:
/// Foreman's macro list hides them.
pub fn missing(commands: &[String], macros: &[String]) -> Vec<String> {
    commands
        .iter()
        .filter(|c| !c.starts_with('_'))
        .filter(|c| !BUILTINS.contains(&c.as_str()))
        .filter(|c| !macros.iter().any(|m| m.eq_ignore_ascii_case(c)))
        .cloned()
        .collect()
}

/// Start and end macro names slicers' stock profiles use, by role.
const START_NAMES: &[&str] = &["PRINT_START", "START_PRINT"];
const END_NAMES: &[&str] = &["PRINT_END", "END_PRINT"];

/// The printer's own name for a start/end macro the file calls but the printer
/// lacks (`PRINT_START` → `START_PRINT`), or None.
pub fn counterpart(missing: &str, macros: &[String]) -> Option<String> {
    let role = [START_NAMES, END_NAMES]
        .into_iter()
        .find(|r| r.iter().any(|n| n.eq_ignore_ascii_case(missing)))?;
    role.iter()
        .filter(|n| !n.eq_ignore_ascii_case(missing))
        .find_map(|n| macros.iter().find(|m| m.eq_ignore_ascii_case(n)))
        .cloned()
}

/// The plain reason Send shows for a file that calls macros the printer lacks.
pub fn reason(missing: &[String], printer: &str, macros: &[String]) -> String {
    let and = |v: &[String]| match v {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let (renamed, absent): (Vec<&String>, Vec<&String>) = missing
        .iter()
        .partition(|m| counterpart(m, macros).is_some());
    let mut out = Vec::new();
    if !renamed.is_empty() {
        let calls: Vec<String> = renamed.iter().map(|m| (*m).clone()).collect();
        let own: Vec<String> = renamed
            .iter()
            .filter_map(|m| counterpart(m, macros))
            .collect();
        out.push(format!(
            "Its start/end G-code calls {}, but {printer} names them {}.",
            and(&calls),
            and(&own)
        ));
    }
    if !absent.is_empty() {
        let calls: Vec<String> = absent.iter().map(|m| (*m).clone()).collect();
        out.push(format!(
            "It calls {}, which {printer} doesn't have.",
            and(&calls)
        ));
    }
    out.push(if absent.is_empty() {
        format!("Re-slice: Foreman now uses {printer}'s own macros.")
    } else {
        "Fix the start/end G-code in Settings › Slicing, then re-slice.".to_owned()
    });
    out.join(" ")
}

/// `gcode` with every call of a start/end macro the printer lacks renamed to the
/// printer's own (`PRINT_START EXTRUDER=… BED=…` → `START_PRINT EXTRUDER=… BED=…`).
/// The parameters are kept. None when nothing needs renaming.
pub fn use_printer_macros(gcode: &str, macros: &[String]) -> Option<String> {
    let mut changed = false;
    let out: Vec<String> = gcode
        .split('\n')
        .map(|line| {
            let Some(cmd) = command_of(line) else {
                return line.to_owned();
            };
            if macros.iter().any(|m| m.eq_ignore_ascii_case(&cmd)) {
                return line.to_owned();
            }
            match counterpart(&cmd, macros) {
                Some(own) => {
                    changed = true;
                    let lead = line.len() - line.trim_start().len();
                    let rest = &line.trim_start()[cmd.len()..];
                    format!("{}{own}{rest}", &line[..lead])
                }
                None => line.to_owned(),
            }
        })
        .collect();
    changed.then(|| out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn commands_are_extended_names_only() {
        assert_eq!(
            command_of("PRINT_START EXTRUDER=220 BED=60").as_deref(),
            Some("PRINT_START")
        );
        assert_eq!(
            command_of("  print_end ; done").as_deref(),
            Some("PRINT_END")
        );
        assert_eq!(command_of("PAUSE").as_deref(), Some("PAUSE"));
        for not in [
            "G1 X10",
            "M104 S200",
            "T0",
            "; PRINT_START",
            "",
            "N10 G1",
            "G92.1",
        ] {
            assert_eq!(command_of(not), None, "{not}");
        }
    }

    #[test]
    fn missing_macros_ignore_builtins_and_case() {
        // The Sim: START_PRINT / END_PRINT; a stock Orca slice calls PRINT_START.
        let sim = m(&["START_PRINT", "END_PRINT", "CANCEL_PRINT", "M600"]);
        let called = m(&[
            "PRINT_START",
            "SET_VELOCITY_LIMIT",
            "EXCLUDE_OBJECT_DEFINE",
            "PRINT_END",
            "_HIDDEN",
        ]);
        assert_eq!(missing(&called, &sim), m(&["PRINT_START", "PRINT_END"]));
        // HellV0: PRINT_START / PRINT_END: nothing missing.
        let v0 = m(&["PRINT_START", "PRINT_END", "M600"]);
        assert!(missing(&called, &v0).is_empty());
        assert!(missing(&m(&["print_start"]), &v0).is_empty());
    }

    #[test]
    fn reason_names_the_printers_own_macro() {
        let sim = m(&["START_PRINT", "END_PRINT"]);
        assert_eq!(
            reason(&m(&["PRINT_START", "PRINT_END"]), "Sim", &sim),
            "Its start/end G-code calls PRINT_START and PRINT_END, but Sim names them START_PRINT and END_PRINT. Re-slice: Foreman now uses Sim's own macros."
        );
        assert_eq!(
            reason(&m(&["NOZZLE_WIPE"]), "Sim", &sim),
            "It calls NOZZLE_WIPE, which Sim doesn't have. Fix the start/end G-code in Settings › Slicing, then re-slice."
        );
    }

    #[test]
    fn start_gcode_is_rewritten_to_the_printers_macros() {
        let orca = "M190 S[bed_temperature_initial_layer_single]\nM109 S[nozzle_temperature_initial_layer]\nPRINT_START EXTRUDER=[nozzle_temperature_initial_layer] BED=[bed_temperature_initial_layer_single]\n; PRINT_START CHAMBER=…";
        let sim = m(&["START_PRINT", "END_PRINT"]);
        assert_eq!(
            use_printer_macros(orca, &sim).as_deref(),
            Some("M190 S[bed_temperature_initial_layer_single]\nM109 S[nozzle_temperature_initial_layer]\nSTART_PRINT EXTRUDER=[nozzle_temperature_initial_layer] BED=[bed_temperature_initial_layer_single]\n; PRINT_START CHAMBER=…")
        );
        assert_eq!(
            use_printer_macros("PRINT_END", &sim).as_deref(),
            Some("END_PRINT")
        );
        // Already right, or no counterpart: nothing to do.
        assert_eq!(use_printer_macros(orca, &m(&["PRINT_START"])), None);
        assert_eq!(use_printer_macros(orca, &m(&["MY_START"])), None);
    }
}
