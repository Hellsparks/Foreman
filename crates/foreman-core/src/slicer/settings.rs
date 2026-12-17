//! Orca's settings: the merged values `--export-settings` writes, and the schema
//! (label, tooltip, type, limits, enum, category, owning preset) generated from
//! Orca's sources by `cargo xtask orca-schema` (assets/orca_settings_schema.json).

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use super::presets::PresetKind;
use crate::error::AppError;

const SCHEMA_JSON: &str = include_str!("../../assets/orca_settings_schema.json");

/// One Orca setting's definition.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SettingDef {
    pub key: String,
    /// float, int, bool, string, percent, float_or_percent, point, point3, enum, other.
    #[serde(rename = "type")]
    pub kind: String,
    /// One value per extruder / variant (Orca stores a list).
    #[serde(default)]
    pub multi: bool,
    /// Which preset holds it: process, filament or machine.
    pub preset: PresetKind,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub full_label: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tooltip: Option<String>,
    /// Unit ("mm", "mm/s", "°C").
    #[serde(default)]
    pub sidetext: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// simple, advanced, develop.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub enum_values: Vec<String>,
    #[serde(default)]
    pub enum_labels: Vec<String>,
    #[serde(default)]
    pub nullable: bool,
}

/// The whole schema file.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SettingsSchema {
    /// The Orca release the schema was generated from.
    pub orca_version: String,
    pub settings: Vec<SettingDef>,
}

/// The bundled schema (parsed once).
pub fn schema() -> &'static SettingsSchema {
    static S: OnceLock<SettingsSchema> = OnceLock::new();
    S.get_or_init(|| {
        serde_json::from_str(SCHEMA_JSON).unwrap_or_else(|e| {
            tracing::error!("orca settings schema is unreadable: {e}");
            SettingsSchema {
                orca_version: String::new(),
                settings: Vec::new(),
            }
        })
    })
}

pub fn def(key: &str) -> Option<&'static SettingDef> {
    schema().settings.iter().find(|d| d.key == key)
}

/// Keys Foreman sets itself or that identify a preset: never taken as overrides.
const RESERVED: &[&str] = &[
    "name",
    "inherits",
    "from",
    "type",
    "version",
    "print_settings_id",
    "printer_settings_id",
    "filament_settings_id",
    "compatible_printers",
    "compatible_printers_condition",
    "compatible_prints",
    "compatible_prints_condition",
    "instantiation",
];

/// Overrides for one preset kind.
pub type KindOverrides = (PresetKind, Map<String, Value>);

/// Overrides sorted into the preset that holds each key. Unknown or reserved keys
/// are refused with the key named.
pub fn split_overrides(overrides: &Map<String, Value>) -> Result<Vec<KindOverrides>, AppError> {
    let mut by: Vec<KindOverrides> = PresetKind::ALL.iter().map(|k| (*k, Map::new())).collect();
    for (k, v) in overrides {
        if RESERVED.contains(&k.as_str()) {
            return Err(AppError::InvalidInput(format!(
                "{k} can't be overridden; pick another preset instead"
            )));
        }
        let d =
            def(k).ok_or_else(|| AppError::InvalidInput(format!("unknown Orca setting {k}")))?;
        if let Some(slot) = by.iter_mut().find(|(kind, _)| *kind == d.preset) {
            slot.1.insert(k.clone(), coerce(d, v));
        }
    }
    Ok(by.into_iter().filter(|(_, m)| !m.is_empty()).collect())
}

/// A value as Orca stores it: strings, and a list for per-extruder keys.
fn coerce(d: &SettingDef, v: &Value) -> Value {
    let one = super::presets::orca_value(v);
    match (&one, d.multi) {
        (Value::Array(_), _) | (_, false) => one,
        (_, true) => Value::Array(vec![one]),
    }
}

/// One merged setting with its definition, for the settings list.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SettingValue {
    pub key: String,
    #[ts(type = "unknown")]
    pub value: Value,
    /// None for keys the schema doesn't know (shown read-only).
    pub preset: Option<PresetKind>,
}

/// The exported settings as a list, schema keys first in schema order (grouped by
/// category), then the rest.
pub fn values_list(exported: &Map<String, Value>) -> Vec<SettingValue> {
    let mut out: Vec<SettingValue> = Vec::with_capacity(exported.len());
    for d in &schema().settings {
        if let Some(v) = exported.get(&d.key) {
            out.push(SettingValue {
                key: d.key.clone(),
                value: v.clone(),
                preset: Some(d.preset),
            });
        }
    }
    for (k, v) in exported {
        if def(k).is_none() {
            out.push(SettingValue {
                key: k.clone(),
                value: v.clone(),
                preset: None,
            });
        }
    }
    out
}
