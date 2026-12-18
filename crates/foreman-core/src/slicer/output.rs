//! What Orca writes after a slice: `result.json` (Linux; written to `--outputdir`)
//! and `plate_N.statistics.json` (`--export-statistics`).

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

/// A slicing warning, with a reason a person can act on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SliceWarning {
    /// Orca's stable class (`--strict` docs), when it gives one.
    pub class: Option<String>,
    /// Orca's own text.
    pub message: String,
    /// Plain-language reason.
    pub reason: String,
}

/// One sliced plate as `result.json` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlateResult {
    pub index: u32,
    pub warning: Option<String>,
}

/// `result.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SliceResult {
    pub return_code: i64,
    /// "Success." or Orca's error.
    pub message: String,
    pub plates: Vec<PlateResult>,
    pub warnings: Vec<SliceWarning>,
}

impl SliceResult {
    pub fn ok(&self) -> bool {
        self.return_code == 0
    }
}

/// Filament used on one plate, per filament slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FilamentUse {
    /// 1-based filament slot.
    pub id: u32,
    pub length_mm: f64,
    pub weight_g: f64,
    pub cost: f64,
}

/// `plate_N.statistics.json` summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlateStats {
    pub index: u32,
    pub time_secs: f64,
    pub weight_g: f64,
    pub cost: f64,
    pub layer_count: u32,
    pub filaments: Vec<FilamentUse>,
}

/// A plain-language reason for a warning class or message.
pub fn warning_reason(class: Option<&str>, message: &str) -> String {
    let text = format!("{} {}", class.unwrap_or(""), message).to_ascii_lowercase();
    let pick = |keys: &[&str]| keys.iter().any(|k| text.contains(k));
    if class == Some("config_value_substituted") && !message.trim().is_empty() {
        // Already plain words (and a setting's name may contain "support" etc.).
        message.trim().to_owned()
    } else if pick(&["support"]) {
        "Parts of the model hang in the air and support is off: turn on support or lay the part on another face.".into()
    } else if pick(&["float", "empty_layer", "empty layer"]) {
        "Some layers are empty or a part floats above the bed: check how the part lies on the bed."
            .into()
    } else if pick(&["conflict", "collision", "clearance"]) {
        "Tool paths collide (G-code path conflict): move the parts further apart.".into()
    } else if pick(&["outside", "out of", "exceed", "bed_size", "printable"]) {
        "Something lies outside the printable area: arrange again or use fewer copies.".into()
    } else if pick(&["temperature", "temp"]) {
        "The filaments on this plate need very different temperatures.".into()
    } else if pick(&["thin", "too small", "tiny"]) {
        "Some features are thinner than the nozzle and may not print.".into()
    } else if message.trim().is_empty() {
        "Orca raised a warning without details.".into()
    } else {
        message.trim().to_owned()
    }
}

fn str_of(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        .map(str::to_owned)
}

fn num_of(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Read `result.json`. None when it is missing or not JSON (Orca crashed, or a
/// platform where it isn't written).
pub fn read_result(path: &Path) -> Option<SliceResult> {
    let v: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let plates = v
        .get("sliced_plates")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| PlateResult {
                    index: p.get("id").and_then(Value::as_u64).unwrap_or(0) as u32,
                    warning: str_of(p, &["warning_message"]).filter(|s| !s.trim().is_empty()),
                })
                .collect()
        })
        .unwrap_or_default();
    let warnings = v
        .get("warnings")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|w| {
                    let (class, mut message) = match w {
                        Value::String(s) => (None, s.clone()),
                        _ => (
                            str_of(w, &["class", "type", "code"]),
                            str_of(w, &["message", "msg", "text", "string"]).unwrap_or_default(),
                        ),
                    };
                    // A setting Orca did not know, from the 3MF project: say which.
                    if class.as_deref() == Some("config_value_substituted") && message.is_empty() {
                        if let Some(key) = str_of(w, &["key"]) {
                            message = format!(
                                "The project's setting {key} = \"{}\" is unknown to this OrcaSlicer; it used \"{}\" instead.",
                                str_of(w, &["old_value"]).unwrap_or_default(),
                                str_of(w, &["new_value"]).unwrap_or_default()
                            );
                        }
                    }
                    SliceWarning {
                        reason: warning_reason(class.as_deref(), &message),
                        class,
                        message,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SliceResult {
        return_code: v.get("return_code").and_then(Value::as_i64).unwrap_or(-1),
        message: str_of(&v, &["error_string"]).unwrap_or_default(),
        plates,
        warnings,
    })
}

/// Read one `plate_N.statistics.json`.
pub fn read_stats(path: &Path, index: u32) -> Option<PlateStats> {
    let v: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let s = v.get("summary")?;
    let filaments = s
        .get("filaments")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| FilamentUse {
                    id: f.get("id").and_then(Value::as_u64).unwrap_or(0) as u32,
                    length_mm: num_of(f, "length"),
                    weight_g: num_of(f, "weight"),
                    cost: num_of(f, "cost"),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(PlateStats {
        index,
        time_secs: num_of(s, "time"),
        weight_g: num_of(s, "weight"),
        cost: num_of(s, "filament_cost"),
        layer_count: s.get("layer_count").and_then(Value::as_u64).unwrap_or(0) as u32,
        filaments,
    })
}

/// `plate_N.<suffix>` files in `dir`, sorted by N.
pub fn plate_files(dir: &Path, suffix: &str) -> Vec<(u32, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<(u32, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name
                .strip_prefix("plate_")?
                .strip_suffix(suffix)?
                .parse()
                .ok()?;
            Some((n, e.path()))
        })
        .collect();
    v.sort_by_key(|(n, _)| *n);
    v
}

/// Every plate's statistics in `dir`.
pub fn read_all_stats(dir: &Path) -> Vec<PlateStats> {
    plate_files(dir, ".statistics.json")
        .into_iter()
        .filter_map(|(n, p)| read_stats(&p, n))
        .collect()
}

/// The JSON object in Orca's stdout (`--inspect-mesh`), skipping Gtk chatter.
pub fn json_in_stdout(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok()
}
