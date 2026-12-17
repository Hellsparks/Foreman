//! Orca presets as Foreman uses them.
//!
//! - [`Overlay`]: a small JSON preset that `inherits` a system or user parent and
//!   sets only what differs. Written into the datadir's user tree with `version`
//!   and `*_settings_id`, the form Orca's CLI resolves (docs/orca-probe.md).
//! - The preset list: system presets from Orca's own trace log
//!   ([`parse_preset_log`]), user and imported ones from the datadir.
//! - Imports from the owner's Orca folder and uploaded bundles.
//! - Printer → machine preset suggestions and process fit.

use std::{
    collections::BTreeMap,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use ts_rs::TS;

use super::datadir::{DataDir, FOREMAN_USER};
use crate::error::AppError;

/// `version` written into overlays (Orca's own presets carry 2.x.0.y).
pub const OVERLAY_VERSION: &str = "2.5.0.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PresetKind {
    Machine,
    Process,
    Filament,
}

impl PresetKind {
    pub const ALL: [PresetKind; 3] = [Self::Machine, Self::Process, Self::Filament];

    /// Folder name in Orca's trees, and the `type` key.
    pub fn dir(self) -> &'static str {
        match self {
            Self::Machine => "machine",
            Self::Process => "process",
            Self::Filament => "filament",
        }
    }

    pub fn settings_id_key(self) -> &'static str {
        match self {
            Self::Machine => "printer_settings_id",
            Self::Process => "print_settings_id",
            Self::Filament => "filament_settings_id",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "machine" | "printer" => Some(Self::Machine),
            "process" | "print" => Some(Self::Process),
            "filament" => Some(Self::Filament),
            _ => None,
        }
    }
}

/// Where a preset comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PresetSource {
    /// Shipped with Orca.
    System,
    /// Copied from the owner's Orca or uploaded.
    Imported,
    /// Made by Foreman.
    Foreman,
}

/// One preset Foreman can slice with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PresetEntry {
    pub name: String,
    pub kind: PresetKind,
    pub source: PresetSource,
    /// System presets: the vendor bundle ("BBL", "Custom", "OrcaFilamentLibrary").
    pub vendor: Option<String>,
    /// User presets: the parent.
    pub inherits: Option<String>,
}

/// A small preset: a parent plus the values that differ.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub kind: PresetKind,
    pub name: String,
    pub inherits: String,
    pub values: Map<String, Value>,
}

/// A file/preset name Orca and every file system accept.
pub fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = joined.trim_matches('.').to_owned();
    if trimmed.is_empty() {
        "preset".into()
    } else {
        trimmed
    }
}

/// Keys that say what a preset is, not how it slices.
const IDENTITY_KEYS: &[&str] = &[
    "type",
    "from",
    "name",
    "inherits",
    "version",
    "filament_settings_id",
    "print_settings_id",
    "printer_settings_id",
    "setting_id",
    "instantiation",
    "is_custom_defined",
];

impl Overlay {
    pub fn new(kind: PresetKind, name: &str, inherits: &str) -> Self {
        Self {
            kind,
            name: safe_name(name),
            inherits: inherits.to_owned(),
            values: Map::new(),
        }
    }

    /// An overlay on `base`. Orca resolves `inherits` of a user preset only to a
    /// system preset, so when `base` is a user preset (imported or Foreman's) its
    /// values are copied in and the overlay inherits its system parent instead.
    pub fn on(dd: &DataDir, kind: PresetKind, name: &str, base: &str) -> Self {
        let mut chain: Vec<Map<String, Value>> = Vec::new();
        let mut parent = base.to_owned();
        // A user preset may inherit another user preset; follow a few levels.
        for _ in 0..8 {
            let Some(o) = read_user(dd, kind, &parent) else {
                break;
            };
            let next = o
                .get("inherits")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            chain.push(o);
            parent = next;
            if parent.is_empty() {
                break;
            }
        }
        let mut overlay = Self::new(kind, name, &parent);
        // Oldest first, so the nearer preset's values win.
        for o in chain.into_iter().rev() {
            for (k, v) in o {
                if !IDENTITY_KEYS.contains(&k.as_str()) {
                    overlay.values.insert(k, v);
                }
            }
        }
        overlay
    }

    /// The preset JSON Orca loads.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        // Setting values first; the identity keys below always win.
        for (k, v) in &self.values {
            o.insert(k.clone(), v.clone());
        }
        o.insert("type".into(), json!(self.kind.dir()));
        o.insert("from".into(), json!("User"));
        o.insert("name".into(), json!(self.name));
        o.insert("inherits".into(), json!(self.inherits));
        o.insert("version".into(), json!(OVERLAY_VERSION));
        let id = match self.kind {
            // Orca stores the filament id as a one-element list.
            PresetKind::Filament => json!([self.name]),
            _ => json!(self.name),
        };
        o.insert(self.kind.settings_id_key().into(), id);
        Value::Object(o)
    }

    /// Write into `user/<who>/<kind>/<name>.json`; returns the path.
    pub fn write(&self, dd: &DataDir, who: &str) -> Result<PathBuf, AppError> {
        let dir = dd.user_dir(who, self.kind);
        fs::create_dir_all(&dir).map_err(|e| AppError::Internal(e.to_string()))?;
        let path = dir.join(format!("{}.json", self.name));
        let text = serde_json::to_string_pretty(&self.to_json())
            .map_err(|e| AppError::Internal(e.to_string()))?;
        fs::write(&path, text).map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(path)
    }
}

/// A user preset in the datadir, by name.
fn read_user(dd: &DataDir, kind: PresetKind, name: &str) -> Option<Map<String, Value>> {
    if name.is_empty() {
        return None;
    }
    let mut files = Vec::new();
    json_files(&dd.user_dir(FOREMAN_USER, kind), &mut files);
    files.into_iter().find_map(|f| {
        let o = match serde_json::from_str::<Value>(&fs::read_to_string(&f).ok()?).ok()? {
            Value::Object(o) => o,
            _ => return None,
        };
        (o.get("name").and_then(Value::as_str) == Some(name)).then_some(o)
    })
}

/// Orca's own per-variant / per-extruder values are lists of strings; a plain
/// override ("0.16", 3, true) becomes the string Orca expects.
pub fn orca_value(v: &Value) -> Value {
    match v {
        Value::String(_) => v.clone(),
        Value::Number(n) => json!(n.to_string()),
        Value::Bool(b) => json!(if *b { "1" } else { "0" }),
        Value::Array(a) => Value::Array(a.iter().map(orca_value).collect()),
        Value::Null => json!(""),
        Value::Object(_) => json!(v.to_string()),
    }
}

/// System presets from Orca's `--debug 5` log: every loaded bundle logs
/// `commit_vendor_preset, got preset <name>, filament_id <id>, from <…>/system/<Vendor>/<kind>/<file>.json`.
/// Abstract parents (`fdm_*`, `* common`, templates) are left out.
pub fn parse_preset_log(log: &str) -> Vec<PresetEntry> {
    let mut seen: BTreeMap<(PresetKind, String), PresetEntry> = BTreeMap::new();
    for line in log.lines() {
        let Some(rest) = line.split("got preset ").nth(1) else {
            continue;
        };
        if !line.contains("commit_vendor_preset") {
            continue;
        }
        let Some((name, tail)) = rest.split_once(", filament_id") else {
            continue;
        };
        let Some(path) = tail.split(" from ").nth(1) else {
            continue;
        };
        let norm = path.replace('\\', "/");
        let Some(after) = norm.split("/system/").last() else {
            continue;
        };
        let mut parts = after.split('/');
        let (Some(vendor), Some(kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(kind) = PresetKind::parse(kind) else {
            continue;
        };
        let name = name.trim();
        let lower = name.to_ascii_lowercase();
        if name.is_empty()
            || lower.starts_with("fdm_")
            || lower.ends_with(" common")
            || lower.contains("template")
        {
            continue;
        }
        seen.entry((kind, name.to_owned()))
            .or_insert_with(|| PresetEntry {
                name: name.to_owned(),
                kind,
                source: PresetSource::System,
                vendor: Some(vendor.to_owned()),
                inherits: None,
            });
    }
    seen.into_values().collect()
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        {
            out.push(p);
        }
    }
}

/// Names of imported presets (the rest of the user tree is Foreman's own).
/// Orca loads user presets only from `user/default/` when no one is signed in, so
/// both live there; this list tells them apart.
const IMPORTED_LIST: &str = "imported-presets.json";

fn imported_names(dd: &DataDir) -> Vec<(PresetKind, String)> {
    fs::read_to_string(dd.root().join(IMPORTED_LIST))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn mark_imported(dd: &DataDir, entries: &[PresetEntry]) {
    let mut all = imported_names(dd);
    for e in entries {
        let k = (e.kind, e.name.clone());
        if !all.contains(&k) {
            all.push(k);
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&all) {
        if let Err(e) = fs::write(dd.root().join(IMPORTED_LIST), text) {
            tracing::warn!("slicer: could not record imported presets: {e}");
        }
    }
}

/// User presets in the datadir (Foreman's and imported ones).
pub fn list_user(dd: &DataDir) -> Vec<PresetEntry> {
    let imported = imported_names(dd);
    let mut out = Vec::new();
    for kind in PresetKind::ALL {
        let mut files = Vec::new();
        json_files(&dd.user_dir(FOREMAN_USER, kind), &mut files);
        for f in files {
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            // Per-slice overlays and scans are Foreman's working files, not choices.
            let name = o.get("name").and_then(Value::as_str).unwrap_or_default();
            if name.is_empty() || name.starts_with("slice-") || name.starts_with("foreman-") {
                continue;
            }
            let source = if imported.contains(&(kind, name.to_owned())) {
                PresetSource::Imported
            } else {
                PresetSource::Foreman
            };
            out.push(PresetEntry {
                name: name.to_owned(),
                kind,
                source,
                vendor: None,
                inherits: o
                    .get("inherits")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }
    out.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    out
}

/// The kind of a preset JSON: its `type` key, else the folder it sat in.
fn kind_of(o: &Map<String, Value>, hint: Option<PresetKind>) -> Option<PresetKind> {
    o.get("type")
        .and_then(Value::as_str)
        .and_then(PresetKind::parse)
        .or(hint)
        .or_else(|| kind_from_keys(o))
}

/// The kind most of a preset's settings belong to (Orca's own exports carry
/// `type`; hand-made files often don't).
fn kind_from_keys(o: &Map<String, Value>) -> Option<PresetKind> {
    for key in [
        "filament_settings_id",
        "print_settings_id",
        "printer_settings_id",
    ] {
        if o.contains_key(key) {
            return PresetKind::ALL
                .into_iter()
                .find(|k| k.settings_id_key() == key);
        }
    }
    let mut counts = [0usize; 3];
    for k in o.keys() {
        if let Some(d) = super::settings::def(k) {
            if let Some(i) = PresetKind::ALL.iter().position(|x| *x == d.preset) {
                counts[i] += 1;
            }
        }
    }
    let (i, n) = counts
        .iter()
        .enumerate()
        .max_by_key(|(_, n)| **n)
        .map(|(i, n)| (i, *n))?;
    (n > 0).then(|| PresetKind::ALL[i])
}

fn kind_from_path(p: &str) -> Option<PresetKind> {
    let lower = p.replace('\\', "/").to_ascii_lowercase();
    lower.split('/').find_map(|seg| match seg {
        "machine" | "printer" => Some(PresetKind::Machine),
        "process" | "print" => Some(PresetKind::Process),
        "filament" | "filaments" => Some(PresetKind::Filament),
        _ => None,
    })
}

/// Make an imported preset loadable: `version` and the settings id must be there
/// (the CLI refuses a user preset without them).
fn complete(mut o: Map<String, Value>, kind: PresetKind) -> Option<(String, Value)> {
    let name = safe_name(o.get("name").and_then(Value::as_str)?);
    o.insert("name".into(), json!(name));
    o.insert("type".into(), json!(kind.dir()));
    if !o
        .get("from")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        o.insert("from".into(), json!("User"));
    }
    if !o.contains_key("version") {
        o.insert("version".into(), json!(OVERLAY_VERSION));
    }
    let key = kind.settings_id_key();
    if !o.contains_key(key) {
        let v = match kind {
            PresetKind::Filament => json!([name]),
            _ => json!(name),
        };
        o.insert(key.into(), v);
    }
    Some((name, Value::Object(o)))
}

/// What an import brought in.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
pub struct ImportReport {
    pub imported: Vec<PresetEntry>,
    /// Plain-language reasons for files left out.
    pub skipped: Vec<String>,
}

fn store_one(
    dd: &DataDir,
    o: Map<String, Value>,
    hint: Option<PresetKind>,
    label: &str,
    report: &mut ImportReport,
) {
    let Some(kind) = kind_of(&o, hint) else {
        report.skipped.push(format!(
            "{label}: not a machine, process or filament preset"
        ));
        return;
    };
    let inherits = o
        .get("inherits")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let Some((name, value)) = complete(o, kind) else {
        report.skipped.push(format!("{label}: has no name"));
        return;
    };
    let dir = dd.user_dir(FOREMAN_USER, kind);
    let text = match serde_json::to_string_pretty(&value) {
        Ok(t) => t,
        Err(e) => {
            report.skipped.push(format!("{label}: {e}"));
            return;
        }
    };
    let res =
        fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join(format!("{name}.json")), text));
    match res {
        Ok(()) => report.imported.push(PresetEntry {
            name,
            kind,
            source: PresetSource::Imported,
            vendor: None,
            inherits,
        }),
        Err(e) => report.skipped.push(format!("{label}: {e}")),
    }
}

/// Copy the owner's Orca user presets (`<orca dir>/user/<id>/{machine,process,filament}/**.json`)
/// into the datadir. The originals are only read.
pub fn import_owner_presets(dd: &DataDir, orca_dir: &Path) -> ImportReport {
    let mut report = ImportReport::default();
    let Ok(accounts) = fs::read_dir(orca_dir.join("user")) else {
        report
            .skipped
            .push(format!("{}: no user presets", orca_dir.display()));
        return report;
    };
    let mut files: Vec<(PresetKind, PathBuf)> = Vec::new();
    for acc in accounts
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
    {
        for kind in PresetKind::ALL {
            let mut found = Vec::new();
            json_files(&acc.join(kind.dir()), &mut found);
            files.extend(found.into_iter().map(|f| (kind, f)));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    for (kind, f) in files {
        let label = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match fs::read_to_string(&f)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            Some(Value::Object(o)) => store_one(dd, o, Some(kind), &label, &mut report),
            _ => report.skipped.push(format!("{label}: not a JSON preset")),
        }
    }
    mark_imported(dd, &report.imported);
    report
}

const MAX_BUNDLE_ENTRY: u64 = 16 << 20;

/// Import an uploaded preset file: one `.json`, or a zip (`.zip`, `.orca_printer`,
/// `.orca_filament`) of JSON presets. Kinds come from each preset's `type`, else
/// its folder inside the zip.
pub fn import_bundle(
    dd: &DataDir,
    file_name: &str,
    bytes: &[u8],
) -> Result<ImportReport, AppError> {
    let mut report = ImportReport::default();
    if bytes.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| {
            AppError::InvalidInput(format!("{file_name}: not a readable zip ({e})"))
        })?;
        for i in 0..zip.len() {
            let Ok(entry) = zip.by_index(i) else { continue };
            let Ok(entry_name) = entry.name().map(|n| n.into_owned()) else {
                continue;
            };
            if entry.is_dir()
                || !entry_name.to_ascii_lowercase().ends_with(".json")
                || entry_name.ends_with("bundle_structure.json")
            {
                continue;
            }
            if entry.size() > MAX_BUNDLE_ENTRY {
                report.skipped.push(format!("{entry_name}: too large"));
                continue;
            }
            let mut text = String::new();
            if entry
                .take(MAX_BUNDLE_ENTRY)
                .read_to_string(&mut text)
                .is_err()
            {
                report.skipped.push(format!("{entry_name}: not text"));
                continue;
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(o)) => {
                    store_one(dd, o, kind_from_path(&entry_name), &entry_name, &mut report)
                }
                _ => report
                    .skipped
                    .push(format!("{entry_name}: not a JSON preset")),
            }
        }
    } else {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(o)) => store_one(dd, o, None, file_name, &mut report),
            _ => {
                return Err(AppError::InvalidInput(format!(
                    "{file_name}: not a JSON preset or a zip of presets"
                )))
            }
        }
    }
    mark_imported(dd, &report.imported);
    Ok(report)
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '+')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The nozzle a machine preset is for ("Bambu Lab A1 0.4 nozzle" → 0.4).
pub fn nozzle_of(machine: &str) -> Option<f64> {
    let w = words(machine);
    w.iter()
        .position(|x| x == "nozzle")
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| w[i].parse().ok())
}

/// A machine preset's name without its nozzle ("Bambu Lab A1 0.4 nozzle" → "bambu lab a1").
fn without_nozzle(machine: &str) -> Option<Vec<String>> {
    let mut w = words(machine);
    let i = w.iter().position(|x| x == "nozzle")?;
    let n = i.checked_sub(1)?;
    w[n].parse::<f64>().ok()?;
    w.drain(n..=i);
    Some(w)
}

/// The same machine for another nozzle ("Bambu Lab A1 0.4 nozzle" at 0.6 →
/// "Bambu Lab A1 0.6 nozzle"), when the preset list has it.
pub fn nozzle_sibling(machine: &str, nozzle: f64, machines: &[PresetEntry]) -> Option<String> {
    if nozzle_of(machine).is_some_and(|n| (n - nozzle).abs() < 0.01) {
        return Some(machine.to_owned());
    }
    let base = without_nozzle(machine)?;
    machines
        .iter()
        .find(|m| {
            nozzle_of(&m.name).is_some_and(|n| (n - nozzle).abs() < 0.01)
                && without_nozzle(&m.name).as_ref() == Some(&base)
        })
        .map(|m| m.name.clone())
}

/// Every nozzle size the preset list has for this machine, smallest first.
pub fn nozzle_family(machine: &str, machines: &[PresetEntry]) -> Vec<f64> {
    let mut out: Vec<f64> = match without_nozzle(machine) {
        Some(base) => machines
            .iter()
            .filter(|m| without_nozzle(&m.name).as_ref() == Some(&base))
            .filter_map(|m| nozzle_of(&m.name))
            .collect(),
        None => nozzle_of(machine).into_iter().collect(),
    };
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    out
}

/// What is known about a printer when suggesting its machine preset.
#[derive(Debug, Clone, Default)]
pub struct PrinterHints {
    /// "A1", "P1S", "Voron 0.1", "Ender-3".
    pub model: Option<String>,
    /// Bambu printers.
    pub bambu: bool,
    /// Klipper / Moonraker.
    pub klipper: bool,
    pub nozzle: Option<f64>,
    /// Slicer printer-profile names set on the printer.
    pub slicer_profiles: Vec<String>,
    /// The printer's name in Foreman ("HellV0").
    pub name: String,
    /// Bed size, mm (x, y).
    pub bed: Option<(f64, f64)>,
    /// `[printer] kinematics` ("corexy").
    pub kinematics: Option<String>,
}

/// Why a machine preset was suggested, surest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SuggestedBy {
    /// A slicer profile name set on the printer.
    Profile,
    /// The model the printer reports (Bambu).
    Model,
    /// The printer's name ("HellV0" → Voron 0.1).
    Name,
    /// Bed size and kinematics.
    Bed,
    /// A generic printer for the firmware.
    Generic,
    /// Another nozzle size of this printer is set up with the same machine.
    Sibling,
}

/// Printer families named in printer names, and the Orca machine family each
/// maps to. Orca has no Voron 0.2 profile: a V0.2 is sliced as a Voron 0.1.
/// `{size}` is the bed size class (250 / 300 / 350), taken from the bed.
const NAME_ALIASES: &[(&[&str], &str)] = &[
    (
        &[
            "v0",
            "v0.1",
            "v0.2",
            "voron0",
            "voron 0",
            "voron 0.1",
            "voron 0.2",
        ],
        "Voron 0.1",
    ),
    (
        &["v2.4", "voron2", "voron2.4", "voron 2", "voron 2.4"],
        "Voron 2.4 {size}",
    ),
    (&["trident", "voron trident"], "Voron Trident {size}"),
    (&["switchwire", "voron switchwire"], "Voron Switchwire"),
];

/// Bed size (square, mm) and kinematics → machine family, for a printer whose
/// name says nothing. Only shapes that are one family in practice.
const BED_SHAPES: &[(f64, &str, &str)] = &[(120.0, "corexy", "Voron 0.1")];

/// A printer name or model in lower case, split on anything but letters, digits and dots.
fn name_phrase(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect()
}

/// The family an alias names, if the printer's name or model carries one.
fn alias_family(text: &str) -> Option<&'static str> {
    let phrase = name_phrase(text);
    let ws: Vec<&str> = phrase.split_whitespace().collect();
    let joined = ws.join(" ");
    for (aliases, family) in NAME_ALIASES {
        for a in *aliases {
            let hit = if a.contains(' ') {
                joined.contains(a)
            } else {
                // A whole word, or the end of a word ("hellv0", "myv2.4").
                ws.iter().any(|w| {
                    *w == *a
                        || (w.ends_with(a) && a.starts_with('v') && {
                            let head = &w[..w.len() - a.len()];
                            head.chars().all(|c| c.is_ascii_alphabetic())
                        })
                })
            };
            if hit {
                return Some(family);
            }
        }
    }
    None
}

/// The bed size class Orca names Voron 2.4 / Trident profiles by.
fn size_class(bed: Option<(f64, f64)>) -> Option<&'static str> {
    let (x, y) = bed?;
    let side = x.max(y);
    [("250", 250.0), ("300", 300.0), ("350", 350.0)]
        .into_iter()
        .min_by(|a, b| (a.1 - side).abs().total_cmp(&(b.1 - side).abs()))
        .map(|(s, _)| s)
}

/// The system machine preset of a family for this nozzle.
fn family_preset(
    family: &str,
    hints: &PrinterHints,
    nozzle: f64,
    machines: &[PresetEntry],
) -> Option<String> {
    let family = if family.contains("{size}") {
        family.replace("{size}", size_class(hints.bed)?)
    } else {
        family.to_owned()
    };
    let want = format!("{family} {} nozzle", fmt_nozzle(nozzle));
    machines
        .iter()
        .filter(|m| m.source == PresetSource::System)
        .find(|m| m.name.eq_ignore_ascii_case(&want))
        .map(|m| m.name.clone())
}

/// The machine preset that best matches a printer, or None.
pub fn suggest_machine(hints: &PrinterHints, machines: &[PresetEntry]) -> Option<String> {
    suggest_machine_by(hints, machines).map(|(m, _)| m)
}

/// The machine preset that best matches a printer, and why. The owner's own copy of
/// the suggested system preset ("Voron 0.1 0.4 nozzle - Copy", which carries the
/// start G-code that works on their printer) wins over the system preset.
pub fn suggest_machine_by(
    hints: &PrinterHints,
    machines: &[PresetEntry],
) -> Option<(String, SuggestedBy)> {
    let (name, by) = suggest_system_by(hints, machines)?;
    if by == SuggestedBy::Profile {
        return Some((name, by));
    }
    Some((own_copy_of(&name, machines).unwrap_or(name), by))
}

/// An imported machine preset that inherits `system`, or is named after it
/// ("<system> - Copy"). The first by name when there are several.
pub fn own_copy_of(system: &str, machines: &[PresetEntry]) -> Option<String> {
    let lower = system.to_ascii_lowercase();
    machines
        .iter()
        .filter(|m| m.source == PresetSource::Imported && m.kind == PresetKind::Machine)
        .filter(|m| {
            m.inherits
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(system))
                || m.name
                    .to_ascii_lowercase()
                    .strip_prefix(&lower)
                    .is_some_and(|rest| {
                        rest.starts_with(' ') || rest.starts_with('-') || rest.starts_with('(')
                    })
        })
        .map(|m| m.name.clone())
        .min()
}

fn suggest_system_by(
    hints: &PrinterHints,
    machines: &[PresetEntry],
) -> Option<(String, SuggestedBy)> {
    let nozzle = hints.nozzle.unwrap_or(0.4);
    let fits_nozzle =
        |m: &PresetEntry| nozzle_of(&m.name).is_none_or(|n| (n - nozzle).abs() < 0.01);
    // 1. A profile name set on the printer, exactly.
    for p in &hints.slicer_profiles {
        if let Some(m) = machines
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(p.trim()))
        {
            return Some((m.name.clone(), SuggestedBy::Profile));
        }
    }
    // 2. The model's words, all present, fewest extra words (A1 ≠ A1 mini).
    if let Some(model) = hints.model.as_deref().filter(|m| !m.trim().is_empty()) {
        let want = words(model);
        let best = machines
            .iter()
            .filter(|m| fits_nozzle(m))
            .filter(|m| !hints.bambu || m.vendor.as_deref().is_none_or(|v| v == "BBL"))
            .filter(|m| {
                let have = words(&m.name);
                want.iter().all(|w| have.contains(w))
            })
            .min_by_key(|m| words(&m.name).len());
        if let Some(m) = best {
            return Some((m.name.clone(), SuggestedBy::Model));
        }
    }
    if !hints.bambu {
        // 3. A family named in the model or the printer's name ("HellV0").
        let named = hints
            .model
            .as_deref()
            .and_then(alias_family)
            .or_else(|| alias_family(&hints.name));
        if let Some(m) = named.and_then(|f| family_preset(f, hints, nozzle, machines)) {
            return Some((m, SuggestedBy::Name));
        }
        // 4. Bed size and kinematics that only one family has.
        if let (Some((x, y)), Some(k)) = (hints.bed, hints.kinematics.as_deref()) {
            let shape = BED_SHAPES.iter().find(|(side, kin, _)| {
                (x - side).abs() < 1.0 && (y - side).abs() < 1.0 && k.eq_ignore_ascii_case(kin)
            });
            if let Some(m) = shape.and_then(|(_, _, f)| family_preset(f, hints, nozzle, machines)) {
                return Some((m, SuggestedBy::Bed));
            }
        }
    }
    // 5. A generic printer for the firmware.
    if hints.klipper {
        let generic = format!("MyKlipper {} nozzle", fmt_nozzle(nozzle));
        if let Some(m) = machines.iter().find(|m| m.name == generic) {
            return Some((m.name.clone(), SuggestedBy::Generic));
        }
    }
    None
}

fn fmt_nozzle(n: f64) -> String {
    let s = format!("{n:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The preset a user or Foreman preset is built on, following `inherits` up to its
/// system preset ("A1 0.4 - Foreman" → "Bambu Lab A1 0.4 nozzle"); the name itself
/// when it inherits nothing. `parent` gives a name's `inherits`.
pub fn root_of(name: &str, parent: impl Fn(&str) -> Option<String>) -> String {
    let mut cur = name.to_owned();
    for _ in 0..8 {
        match parent(&cur) {
            Some(p) if !p.is_empty() && p != cur => cur = p,
            _ => break,
        }
    }
    cur
}

/// [`process_fits`] for presets of any source: user and Foreman presets are judged
/// by the system presets they are built on.
pub fn preset_fits(
    process: &PresetEntry,
    machine: &str,
    machines: &[&PresetEntry],
    processes: &[&PresetEntry],
) -> bool {
    let parent = |list: &[&PresetEntry], n: &str| {
        list.iter()
            .find(|p| p.name == n)
            .and_then(|p| p.inherits.clone())
    };
    let m = root_of(machine, |n| parent(machines, n));
    process_fits(&process.name, machine)
        || process_fits(&process.name, &m)
        || process_fits(&root_of(&process.name, |n| parent(processes, n)), &m)
}

/// Does a process preset fit a machine? Orca names them `<quality> @<machine tag>`
/// ("0.20mm Standard @BBL A1", "0.20mm Standard @MyKlipper", "… @BBL A1 0.2 nozzle").
/// Every word of the tag must be in the machine's name (BBL = Bambu Lab), and a
/// nozzle in the tag must be the machine's (no nozzle in the tag = 0.4).
pub fn process_fits(process: &str, machine: &str) -> bool {
    let Some((_, tag)) = process.rsplit_once('@') else {
        return false;
    };
    let mut m = words(machine);
    if m.contains(&"bambu".to_owned()) {
        m.push("bbl".into());
    }
    let tw = words(tag);
    let tag_nozzle = nozzle_of(tag);
    let machine_nozzle = nozzle_of(machine).unwrap_or(0.4);
    let nozzle_ok = (tag_nozzle.unwrap_or(0.4) - machine_nozzle).abs() < 0.01;
    let rest: Vec<&String> = tw
        .iter()
        .filter(|w| *w != "nozzle" && w.parse::<f64>().is_err())
        .collect();
    nozzle_ok && !rest.is_empty() && rest.iter().all(|w| m.contains(w))
}
