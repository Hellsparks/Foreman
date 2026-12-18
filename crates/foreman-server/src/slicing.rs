//! Slicing with OrcaSlicer (docs/slicer.md): the backend found at startup, the
//! preset list, one-at-a-time slice jobs and their pending results.
//!
//! A job copies its models into its own folder (a Flatpak Orca is granted that
//! folder and Foreman's Orca datadir only), writes `slice-<job>-…` overlay presets
//! (the printer's machine/process, one per filament, with the overrides), runs Orca
//! and keeps the `.gcode.3mf` until Save (Library folder "Sliced") or Discard.
//! A finished job is written to `job.json` in its folder, so pending results survive
//! a restart; finished jobs expire after [`KEEP_FINISHED`].

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use foreman_core::{
    domain::{FirmwareKind, QueueSource},
    error::AppError,
    events::ServerEvent,
    exports::orca_profile,
    repo::{
        self,
        slicer::{round_nozzle, PrinterMapping},
    },
    slicer::{
        datadir::{owner_orca_dirs, DataDir, FOREMAN_USER},
        discover::{discover, Env},
        job::{RefusedPlate, SliceJobInfo, SliceState},
        mesh::{bed_centre, Mesh},
        output::SliceWarning,
        presets::{
            self, suggest_machine_by, Overlay, PresetEntry, PresetKind, PrinterHints, SuggestedBy,
        },
        settings::{self, SettingValue},
        Ground, LocalCli, OrcaStatus, SliceOutcome, SliceSpec, SlicerBackend,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use ts_rs::TS;

use crate::{exports, spools, state::AppState};

/// Setting key: an Orca binary to use before searching.
pub const ORCA_PATH_KEY: &str = "slicer.orca_path";
/// Library folder for saved slices.
pub const SLICED_FOLDER: &str = "Sliced";
const SWATCH_FOLDER: &str = "Sliced/Swatches";
/// Longest a slice may run.
const SLICE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Filament used when nothing better is known.
const FALLBACK_FILAMENT: &str = "Generic PLA @System";
/// How long a finished job (and its pending file) is kept.
pub const KEEP_FINISHED: Duration = Duration::from_secs(24 * 3600);
const JOB_FILE: &str = "job.json";

fn io(e: std::io::Error) -> AppError {
    AppError::Internal(format!("slicer files: {e}"))
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// Which filament a slice uses, most specific first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FilamentPick {
    /// The spool in this tool / AMS slot of the slice's printer (0-based).
    pub slot: Option<u32>,
    #[ts(type = "number | null")]
    pub spool_id: Option<i64>,
    #[ts(type = "number | null")]
    pub filament_id: Option<i64>,
    /// An Orca filament preset by name.
    pub preset: Option<String>,
}

/// One model in a slice.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SlicePart {
    /// A Library file (STL or 3MF).
    #[ts(type = "number")]
    pub library_id: i64,
    /// Copies of this part (at least 1).
    #[serde(default = "one")]
    pub copies: u32,
    /// 1-based index into the request's `filaments`.
    #[serde(default = "one")]
    pub filament: u32,
    /// The face that lies on the bed. `normal` works per part (STL only);
    /// `point` and `largest` only when the slice has one part.
    pub ground: Option<Ground>,
    /// A 3MF this OrcaSlicer can't open as a project: slice only its geometry (one
    /// plate, laid out as the project has it) with the picked presets. The project's
    /// own settings, colour painting, modifiers and other plates are left behind.
    #[serde(default)]
    pub model_only: bool,
    /// The 3MF plate for `model_only` (default: the first plate with parts).
    #[serde(default)]
    #[ts(type = "number | null")]
    pub plate: Option<u32>,
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SliceRequest {
    /// The printer whose mapping supplies machine / process presets and slots.
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// Nozzle size (mm) whose mapping to use; default: the printer's current one.
    #[serde(default)]
    pub nozzle: Option<f64>,
    /// Machine preset; default: the printer's mapping.
    pub machine: Option<String>,
    /// Process preset; default: the mapping's default process.
    pub process: Option<String>,
    pub parts: Vec<SlicePart>,
    /// Filaments; empty = the printer's first slot, else Generic PLA.
    #[serde(default)]
    pub filaments: Vec<FilamentPick>,
    #[serde(default = "yes")]
    pub arrange: bool,
    #[serde(default)]
    pub orient: bool,
    /// Setting overrides (keys from `GET /api/slicing/schema`); written into the
    /// slice's own presets, never into the base presets.
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub overrides: Map<String, Value>,
    /// Name for the result (without extension); default: the first part's name.
    pub name: Option<String>,
    /// Slice one plate of a multi-plate project (1-based); null = every plate.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub plate: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SaveRequest {
    /// `3mf` (the `.gcode.3mf`, Bambu's format) or `gcode` (one file per plate);
    /// default: 3mf for Bambu printers, gcode otherwise.
    pub format: Option<String>,
    /// Library folder; default "Sliced".
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SwatchRequest {
    #[ts(type = "number")]
    pub printer_id: i64,
    /// The swatch's filament: a spool, a filament or a slot of the printer.
    #[serde(default)]
    pub filament: FilamentPick,
    /// Text; default: "Vendor Material" / name of the filament.
    pub line1: Option<String>,
    pub line2: Option<String>,
    /// Nozzle size; default: the printer's current one.
    #[serde(default)]
    pub nozzle: Option<f64>,
    /// Wait for the slice and save it before answering (default true).
    #[serde(default = "yes")]
    pub wait: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SettingsRequest {
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    #[serde(default)]
    pub nozzle: Option<f64>,
    pub machine: Option<String>,
    pub process: Option<String>,
    #[serde(default)]
    pub filaments: Vec<FilamentPick>,
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub overrides: Map<String, Value>,
}

/// The slicer's state for the API.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SlicingStatus {
    pub orca: OrcaStatus,
    /// The Orca binary set in Settings (searched first).
    pub orca_path: Option<String>,
    /// Orca version whose profiles are in Foreman's datadir.
    pub profiles_version: Option<String>,
    pub preset_count: usize,
    pub queued: usize,
    pub running: bool,
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct Job {
    info: SliceJobInfo,
    #[serde(skip)]
    cancel: CancellationToken,
    #[serde(skip)]
    dir: PathBuf,
    /// The pending `.gcode.3mf` and plate G-code.
    outcome: Option<SliceOutcome>,
    /// What it was made from (stored with a saved file).
    sources: Value,
    settings: Value,
    firmware: Option<FirmwareKind>,
}

impl Job {
    /// Finished jobs are written down so they outlive a restart.
    fn persist(&self) {
        if !self.info.state.finished() || !self.dir.is_dir() {
            return;
        }
        match serde_json::to_vec(self) {
            Ok(b) => {
                if let Err(e) = std::fs::write(self.dir.join(JOB_FILE), b) {
                    warn!("slicer: could not keep job {}: {e}", self.info.id);
                }
            }
            Err(e) => warn!("slicer: could not keep job {}: {e}", self.info.id),
        }
    }

    /// Finished more than [`KEEP_FINISHED`] ago.
    fn expired(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.info.state.finished()
            && self
                .info
                .finished_at
                .as_deref()
                .or(Some(self.info.created_at.as_str()))
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .is_none_or(|t| {
                    now.signed_duration_since(t)
                        .to_std()
                        .is_ok_and(|d| d > KEEP_FINISHED)
                })
    }
}

/// Jobs a previous run left: finished ones within [`KEEP_FINISHED`] come back;
/// everything else in the work folder (unfinished jobs, scratch folders) is removed.
fn restore(work: &Path) -> HashMap<String, Job> {
    let mut jobs = HashMap::new();
    let Ok(rd) = std::fs::read_dir(work) else {
        return jobs;
    };
    let now = chrono::Utc::now();
    for e in rd.flatten() {
        let dir = e.path();
        let job = std::fs::read(dir.join(JOB_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Job>(&b).ok());
        match job {
            Some(mut j) if j.info.state.finished() && !j.expired(now) => {
                j.dir = dir;
                // The files must still be there.
                let whole = j.outcome.as_ref().is_none_or(|o| o.three_mf.is_file());
                if whole {
                    jobs.insert(j.info.id.clone(), j);
                    continue;
                }
                let _ = std::fs::remove_dir_all(&j.dir);
            }
            _ => {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
    if !jobs.is_empty() {
        info!(
            jobs = jobs.len(),
            "slicer: kept slice results from before the restart"
        );
    }
    jobs
}

pub struct Slicing {
    backend: RwLock<Option<Arc<dyn SlicerBackend>>>,
    status: RwLock<OrcaStatus>,
    presets: RwLock<Vec<PresetEntry>>,
    datadir: DataDir,
    work: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
    slot: Semaphore,
    bus: Arc<broadcast::Sender<ServerEvent>>,
}

impl Slicing {
    pub fn new(data_dir: &Path, bus: Arc<broadcast::Sender<ServerEvent>>) -> Self {
        let work = data_dir.join("slicing");
        let jobs = restore(&work);
        Self {
            backend: RwLock::new(None),
            status: RwLock::new(OrcaStatus::not_found("not searched yet", Vec::new())),
            presets: RwLock::new(Vec::new()),
            datadir: DataDir::new(data_dir.join("orca")),
            work,
            jobs: Mutex::new(jobs),
            slot: Semaphore::new(1),
            bus,
        }
    }

    /// For tests: use this backend instead of searching.
    #[cfg(test)]
    pub async fn set_backend(&self, b: Arc<dyn SlicerBackend>, presets: Vec<PresetEntry>) {
        *self.status.write().await = b.info();
        *self.presets.write().await = presets;
        *self.backend.write().await = Some(b);
    }

    pub fn datadir(&self) -> &DataDir {
        &self.datadir
    }

    async fn backend(&self) -> Result<Arc<dyn SlicerBackend>, AppError> {
        self.backend.read().await.clone().ok_or_else(|| {
            AppError::InvalidInput(
                "OrcaSlicer was not found. Install OrcaSlicer 2.5 or newer (any way: Flatpak, AppImage, package) and re-scan.".into(),
            )
        })
    }

    /// Find Orca, refresh the profile copy and the preset list.
    pub async fn rescan(&self, pool: &sqlx::SqlitePool) -> OrcaStatus {
        let override_path = repo::setting::get(pool, ORCA_PATH_KEY)
            .await
            .ok()
            .flatten()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        let (found, mut status) = discover(&Env::system(override_path)).await;
        let Some((launcher, probe)) = found else {
            info!(reason = ?status.reason, "slicer: no usable OrcaSlicer");
            *self.backend.write().await = None;
            self.presets.write().await.clear();
            *self.status.write().await = status.clone();
            return status;
        };
        let mut sources = launcher.profile_dirs();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        // The owner's Orca keeps a copy of the bundles it was last run with.
        sources.extend(
            owner_orca_dirs(home.as_deref())
                .into_iter()
                .map(|d| d.join("system")),
        );
        let dd = self.datadir.clone();
        let version = probe.version.to_string();
        let prepared = tokio::task::spawn_blocking(move || dd.prepare(&version, &sources))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))
            .and_then(|r| r);
        if let Err(e) = prepared {
            warn!("slicer: profiles: {e}");
            status.found = false;
            status.reason = Some(format!("Orca's printer profiles could not be copied: {e}"));
            *self.backend.write().await = None;
            *self.status.write().await = status.clone();
            return status;
        }
        let cli: Arc<dyn SlicerBackend> = Arc::new(LocalCli::new(
            launcher,
            status.clone(),
            self.datadir.clone(),
        ));
        let scan_dir = self.work.join("preset-scan");
        let list = match std::fs::create_dir_all(&scan_dir) {
            Ok(()) => cli.system_presets(&scan_dir).await,
            Err(e) => Err(io(e)),
        };
        let _ = std::fs::remove_dir_all(&scan_dir);
        match list {
            Ok(list) => {
                info!(presets = list.len(), how = ?status.how, "slicer: OrcaSlicer ready");
                *self.presets.write().await = list;
            }
            Err(e) => {
                warn!("slicer: preset list: {e}");
                status.found = false;
                status.reason = Some(format!("Orca's preset list could not be read: {e}"));
                *self.backend.write().await = None;
                *self.status.write().await = status.clone();
                return status;
            }
        }
        *self.backend.write().await = Some(cli);
        *self.status.write().await = status.clone();
        status
    }

    pub async fn status(&self, pool: &sqlx::SqlitePool) -> SlicingStatus {
        let jobs = self.jobs.lock().await;
        SlicingStatus {
            orca: self.status.read().await.clone(),
            orca_path: repo::setting::get(pool, ORCA_PATH_KEY).await.ok().flatten(),
            profiles_version: self.datadir.bundled_version(),
            preset_count: self.presets.read().await.len() + presets::list_user(&self.datadir).len(),
            queued: jobs
                .values()
                .filter(|j| j.info.state == SliceState::Queued)
                .count(),
            running: jobs.values().any(|j| j.info.state == SliceState::Slicing),
        }
    }

    /// System presets plus imported and Foreman's own.
    pub async fn presets(&self) -> Vec<PresetEntry> {
        let mut all = self.presets.read().await.clone();
        all.extend(presets::list_user(&self.datadir));
        all
    }

    async fn has_preset(&self, kind: PresetKind, name: &str) -> bool {
        self.presets
            .read()
            .await
            .iter()
            .any(|p| p.kind == kind && p.name == name)
            || presets::list_user(&self.datadir)
                .iter()
                .any(|p| p.kind == kind && p.name == name)
    }

    async fn require_preset(&self, kind: PresetKind, name: &str) -> Result<(), AppError> {
        if self.has_preset(kind, name).await {
            Ok(())
        } else {
            Err(AppError::InvalidInput(format!(
                "No {} preset named \"{name}\" in OrcaSlicer.",
                kind.dir()
            )))
        }
    }

    pub async fn jobs(&self) -> Vec<SliceJobInfo> {
        let mut v: Vec<SliceJobInfo> = self
            .jobs
            .lock()
            .await
            .values()
            .map(|j| j.info.clone())
            .collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub async fn job(&self, id: &str) -> Result<SliceJobInfo, AppError> {
        self.jobs
            .lock()
            .await
            .get(id)
            .map(|j| j.info.clone())
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))
    }

    async fn update(&self, id: &str, f: impl FnOnce(&mut Job)) -> Option<SliceJobInfo> {
        let info = {
            let mut jobs = self.jobs.lock().await;
            let job = jobs.get_mut(id)?;
            f(job);
            job.persist();
            job.info.clone()
        };
        let _ = self.bus.send(ServerEvent::SliceJob { job: info.clone() });
        Some(info)
    }

    pub async fn cancel(&self, id: &str) -> Result<SliceJobInfo, AppError> {
        let info = self
            .update(id, |j| {
                if !j.info.state.finished() {
                    j.cancel.cancel();
                    if j.info.state == SliceState::Queued {
                        j.info.state = SliceState::Cancelled;
                        j.info.finished_at = Some(now());
                    }
                }
            })
            .await
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))?;
        Ok(info)
    }

    /// Drop a job and its files (a running one is cancelled first).
    pub async fn discard(&self, id: &str) -> Result<SliceJobInfo, AppError> {
        let job = self
            .jobs
            .lock()
            .await
            .remove(id)
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))?;
        job.cancel.cancel();
        let dir = job.dir.clone();
        let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir)).await;
        let mut info = job.info;
        if info.state != SliceState::Saved {
            info.state = SliceState::Discarded;
        }
        let _ = self.bus.send(ServerEvent::SliceJob { job: info.clone() });
        Ok(info)
    }

    /// A plate's G-code of a finished job (1-based plate).
    pub async fn gcode_path(&self, id: &str, plate: u32) -> Result<PathBuf, AppError> {
        let jobs = self.jobs.lock().await;
        let job = jobs
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))?;
        let out = job
            .outcome
            .as_ref()
            .ok_or_else(|| AppError::InvalidInput("This slice has no result yet.".into()))?;
        let want = format!("plate_{plate}.gcode");
        out.gcode
            .iter()
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == want))
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("plate {plate}")))
    }

    /// The pending `.gcode.3mf` of a finished job.
    pub async fn three_mf_path(&self, id: &str) -> Result<(PathBuf, String), AppError> {
        let jobs = self.jobs.lock().await;
        let job = jobs
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))?;
        let out = job
            .outcome
            .as_ref()
            .ok_or_else(|| AppError::InvalidInput("This slice has no result yet.".into()))?;
        Ok((out.three_mf.clone(), job.info.name.clone()))
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_owned()
}

// ---------------------------------------------------------------------------
// Printer mapping
// ---------------------------------------------------------------------------

async fn hints(s: &AppState, printer_id: i64) -> Result<(PrinterHints, FirmwareKind), AppError> {
    let printer = repo::printer::get(&s.foreman_db.pool, printer_id).await?;
    let caps = s.driver_manager.get_capabilities(printer_id).await;
    let firmware = printer.firmware;
    Ok((
        PrinterHints {
            // A Bambu printer that is off still names its model in its serial number.
            model: caps
                .as_ref()
                .and_then(|c| c.printer_model.clone())
                .or_else(|| {
                    printer
                        .serial_number
                        .as_deref()
                        .and_then(foreman_core::drivers::bambu::model_from_serial)
                        .map(str::to_owned)
                }),
            bambu: firmware == FirmwareKind::Bambu,
            klipper: firmware == FirmwareKind::Moonraker,
            nozzle: caps.as_ref().and_then(|c| c.nozzle_diameter),
            slicer_profiles: printer.slicer_profiles.clone(),
            name: printer.name.clone(),
            bed: caps.as_ref().and_then(|c| c.bed_size),
            kinematics: caps
                .as_ref()
                .and_then(|c| c.shaketune.as_ref())
                .and_then(|t| t.kinematics.clone()),
        },
        firmware,
    ))
}

fn default_process(
    machine: &str,
    machines: &[&PresetEntry],
    processes: &[&PresetEntry],
) -> Option<String> {
    let fits: Vec<&&PresetEntry> = processes
        .iter()
        .filter(|p| presets::preset_fits(p, machine, machines, processes))
        .collect();
    fits.iter()
        .find(|p| p.name.starts_with("0.20mm Standard"))
        .or_else(|| fits.iter().find(|p| p.name.contains(" Standard ")))
        .or_else(|| fits.first())
        .map(|p| p.name.clone())
}

/// Machine and process presets, split by kind.
async fn preset_lists(s: &AppState) -> (Vec<PresetEntry>, Vec<PresetEntry>) {
    let all = s.slicing.presets().await;
    let (machines, rest): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|p| p.kind == PresetKind::Machine);
    let processes = rest
        .into_iter()
        .filter(|p| p.kind == PresetKind::Process)
        .collect();
    (machines, processes)
}

/// The nozzle a printer has fitted (what it reports) and the one a slice uses by
/// default: Bambu's reported nozzle; others the last one sliced for, then the
/// configured one; then the only one set up; else 0.4.
pub struct NozzleFacts {
    pub installed: Option<f64>,
    pub current: f64,
}

pub async fn nozzle_facts(s: &AppState, printer_id: i64) -> Result<NozzleFacts, AppError> {
    let pool = &s.foreman_db.pool;
    let (h, firmware) = hints(s, printer_id).await?;
    let installed = h.nozzle.filter(|n| *n > 0.0).map(round_nozzle);
    let last = repo::slicer::last_nozzle(pool, printer_id).await?;
    let mapped = repo::slicer::for_printer(pool, printer_id).await?;
    let only = match mapped.as_slice() {
        [one] => one.nozzle,
        _ => None,
    };
    let current = if firmware == FirmwareKind::Bambu {
        installed.or(last)
    } else {
        last.or(installed)
    }
    .or(only)
    .unwrap_or(0.4);
    Ok(NozzleFacts {
        installed,
        current: round_nozzle(current),
    })
}

/// A mapping for `nozzle` made from another nozzle's mapping of the same printer
/// (Orca's sibling machine preset, its default process).
fn derive_mapping(
    from: &[PrinterMapping],
    nozzle: f64,
    machines: &[PresetEntry],
    processes: &[&PresetEntry],
) -> Option<PrinterMapping> {
    from.iter().find_map(|m| {
        let machine = presets::nozzle_sibling(&m.machine_preset, nozzle, machines)?;
        Some(PrinterMapping {
            nozzle: Some(round_nozzle(nozzle)),
            default_process: default_process(
                &machine,
                &machines.iter().collect::<Vec<_>>(),
                processes,
            ),
            allowed_processes: Vec::new(),
            swatch_process: None,
            machine_preset: machine,
        })
    })
}

/// One nozzle size of a printer: its mapping, or what Foreman would pick.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct NozzleView {
    pub nozzle: f64,
    /// The printer reports this nozzle fitted.
    pub installed: bool,
    pub mapping: Option<PrinterMapping>,
    pub suggestion: Option<PrinterMapping>,
    /// Why the suggestion was made: `model` and `profile` are sure, `name` and `bed`
    /// are good guesses, `generic` is a fallback.
    pub suggested_by: Option<SuggestedBy>,
    /// Processes that fit the mapping's (or suggestion's) machine.
    pub processes: Vec<String>,
}

/// A printer's slicing setup, per nozzle size.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct MappingView {
    #[ts(type = "number")]
    pub printer_id: i64,
    /// The nozzle the printer reports fitted, if it does.
    pub installed: Option<f64>,
    /// The nozzle a slice uses when it names none.
    pub current: f64,
    /// Smallest first.
    pub nozzles: Vec<NozzleView>,
}

fn fitting(machine: &str, machines: &[&PresetEntry], processes: &[&PresetEntry]) -> Vec<String> {
    processes
        .iter()
        .filter(|p| !machine.is_empty() && presets::preset_fits(p, machine, machines, processes))
        .map(|p| p.name.clone())
        .collect()
}

pub async fn mapping_view(s: &AppState, printer_id: i64) -> Result<MappingView, AppError> {
    let mapped = repo::slicer::for_printer(&s.foreman_db.pool, printer_id).await?;
    let (machines, procs) = preset_lists(s).await;
    let processes: Vec<&PresetEntry> = procs.iter().collect();
    let ms: Vec<&PresetEntry> = machines.iter().collect();
    let (h, _) = hints(s, printer_id).await?;
    let facts = nozzle_facts(s, printer_id).await?;
    let suggest_at = |n: f64| {
        derive_mapping(&mapped, n, &machines, &processes)
            .map(|m| (m, SuggestedBy::Sibling))
            .or_else(|| {
                let hn = PrinterHints {
                    nozzle: Some(n),
                    ..h.clone()
                };
                suggest_machine_by(&hn, &machines)
                    .filter(|(m, _)| presets::nozzle_of(m).is_none_or(|x| (x - n).abs() < 0.01))
                    .map(|(m, by)| {
                        (
                            PrinterMapping {
                                nozzle: Some(n),
                                default_process: default_process(&m, &ms, &processes),
                                allowed_processes: Vec::new(),
                                swatch_process: None,
                                machine_preset: m,
                            },
                            by,
                        )
                    })
            })
    };
    // Sizes: the ones set up, the machine's other sizes in Orca, the fitted one.
    let mut sizes: Vec<f64> = mapped.iter().filter_map(|m| m.nozzle).collect();
    let family_of = mapped
        .first()
        .map(|m| m.machine_preset.clone())
        .or_else(|| suggest_at(facts.current).map(|(m, _)| m.machine_preset));
    if let Some(m) = &family_of {
        sizes.extend(presets::nozzle_family(m, &machines));
    }
    sizes.extend(facts.installed);
    sizes.push(facts.current);
    let mut sizes: Vec<f64> = sizes.into_iter().map(round_nozzle).collect();
    sizes.sort_by(f64::total_cmp);
    sizes.dedup_by(|a, b| (*a - *b).abs() < 0.001);
    let nozzles = sizes
        .into_iter()
        .map(|n| {
            let mapping = mapped
                .iter()
                .find(|m| m.nozzle.is_some_and(|x| (x - n).abs() < 0.001))
                .cloned();
            let (suggestion, suggested_by) = if mapping.is_some() {
                (None, None)
            } else {
                suggest_at(n).map_or((None, None), |(m, by)| (Some(m), Some(by)))
            };
            let machine = mapping
                .as_ref()
                .or(suggestion.as_ref())
                .map(|m| m.machine_preset.clone())
                .unwrap_or_default();
            NozzleView {
                nozzle: n,
                installed: facts.installed.is_some_and(|x| (x - n).abs() < 0.001),
                processes: fitting(&machine, &ms, &processes),
                mapping,
                suggestion,
                suggested_by,
            }
        })
        .collect();
    Ok(MappingView {
        printer_id,
        installed: facts.installed,
        current: facts.current,
        nozzles,
    })
}

/// Save one nozzle's mapping. The first mapping of a printer also sets up its other
/// nozzle sizes that Orca has presets for (same machine, default process).
pub async fn put_mapping(
    s: &AppState,
    printer_id: i64,
    mut m: PrinterMapping,
) -> Result<MappingView, AppError> {
    let pool = &s.foreman_db.pool;
    repo::printer::get(pool, printer_id).await?;
    let sl = &s.slicing;
    sl.require_preset(PresetKind::Machine, &m.machine_preset)
        .await?;
    for p in m
        .default_process
        .iter()
        .chain(m.swatch_process.iter())
        .chain(m.allowed_processes.iter())
    {
        sl.require_preset(PresetKind::Process, p).await?;
    }
    if let Some(d) = &m.default_process {
        if !m.allowed_processes.is_empty() && !m.allowed_processes.contains(d) {
            return Err(AppError::InvalidInput(
                "The default process must be one of the allowed processes.".into(),
            ));
        }
    }
    let named = presets::nozzle_of(&m.machine_preset);
    let nozzle = m.nozzle.or(named).map(round_nozzle).ok_or_else(|| {
        AppError::InvalidInput("Say which nozzle size this profile is for.".into())
    })?;
    if named.is_some_and(|n| (n - nozzle).abs() > 0.001) {
        return Err(AppError::InvalidInput(format!(
            "\"{}\" is for another nozzle than {nozzle} mm.",
            m.machine_preset
        )));
    }
    m.nozzle = Some(nozzle);
    let before = repo::slicer::for_printer(pool, printer_id).await?;
    repo::slicer::put(pool, printer_id, &m).await?;
    if before.is_empty() {
        let (machines, procs) = preset_lists(s).await;
        let processes: Vec<&PresetEntry> = procs.iter().collect();
        let from = std::slice::from_ref(&m);
        for n in presets::nozzle_family(&m.machine_preset, &machines) {
            if (n - nozzle).abs() < 0.001 {
                continue;
            }
            if let Some(sib) = derive_mapping(from, n, &machines, &processes) {
                repo::slicer::put(pool, printer_id, &sib).await?;
            }
        }
    }
    mapping_view(s, printer_id).await
}

/// The qualities (process presets) offered for a printer at one nozzle size.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ProcessList {
    pub nozzle: f64,
    /// The printer reports this nozzle fitted (None: it reports none).
    pub installed: Option<bool>,
    /// Set up for this nozzle (else slicing it is refused).
    pub mapped: bool,
    pub machine: Option<String>,
    pub default_process: Option<String>,
    pub processes: Vec<String>,
}

pub async fn process_list(
    s: &AppState,
    printer_id: i64,
    nozzle: Option<f64>,
) -> Result<ProcessList, AppError> {
    let facts = nozzle_facts(s, printer_id).await?;
    let nozzle = nozzle.map(round_nozzle).unwrap_or(facts.current);
    let mapping = mapping_at(s, printer_id, nozzle).await?;
    let (machines, procs) = preset_lists(s).await;
    let ms: Vec<&PresetEntry> = machines.iter().collect();
    let processes: Vec<&PresetEntry> = procs.iter().collect();
    let list = match &mapping {
        Some(m) if !m.allowed_processes.is_empty() => m.allowed_processes.clone(),
        Some(m) => fitting(&m.machine_preset, &ms, &processes),
        None => Vec::new(),
    };
    Ok(ProcessList {
        nozzle,
        installed: facts.installed.map(|n| (n - nozzle).abs() < 0.001),
        mapped: mapping.is_some(),
        machine: mapping.as_ref().map(|m| m.machine_preset.clone()),
        default_process: mapping.and_then(|m| m.default_process),
        processes: list,
    })
}

/// The mapping a printer slices with at a nozzle: the stored one, else one derived
/// from another nozzle's mapping of that printer.
async fn mapping_at(
    s: &AppState,
    printer_id: i64,
    nozzle: f64,
) -> Result<Option<PrinterMapping>, AppError> {
    let pool = &s.foreman_db.pool;
    if let Some(m) = repo::slicer::get(pool, printer_id, nozzle).await? {
        return Ok(Some(m));
    }
    let all = repo::slicer::for_printer(pool, printer_id).await?;
    if all.is_empty() {
        return Ok(None);
    }
    let (machines, procs) = preset_lists(s).await;
    let processes: Vec<&PresetEntry> = procs.iter().collect();
    Ok(derive_mapping(&all, nozzle, &machines, &processes))
}

// ---------------------------------------------------------------------------
// Start / end G-code per printer
// ---------------------------------------------------------------------------

/// The start and end G-code a printer slices with, in place of its machine
/// preset's (None: the preset's own). Stored as a setting, one per printer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterGcode {
    pub start: Option<String>,
    pub end: Option<String>,
}

/// `GET /api/slicing/printers/{id}/gcode`: what the printer slices with now, the
/// preset's own, the printer's macros, and a fix when the G-code calls a start/end
/// macro the printer lacks.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct GcodeView {
    /// Saved for this printer (None: the preset's own is used).
    pub saved: PrinterGcode,
    /// The machine preset's own, as Orca resolves it (None: not set up, or Orca missing).
    pub preset_start: Option<String>,
    pub preset_end: Option<String>,
    pub machine: Option<String>,
    /// The printer's Klipper macros (empty: not Klipper, or not read yet).
    pub macros: Vec<String>,
    /// The G-code in use with the printer's own start/end macro names, when it
    /// calls one the printer lacks.
    pub fixed_start: Option<String>,
    pub fixed_end: Option<String>,
    /// Plain reason when the G-code in use calls macros the printer lacks.
    pub problem: Option<String>,
}

fn gcode_key(printer_id: i64) -> String {
    format!("slicing.gcode.{printer_id}")
}

pub async fn printer_gcode(s: &AppState, printer_id: i64) -> PrinterGcode {
    repo::setting::get(&s.foreman_db.pool, &gcode_key(printer_id))
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

pub async fn put_printer_gcode(
    s: &AppState,
    printer_id: i64,
    g: PrinterGcode,
) -> Result<GcodeView, AppError> {
    repo::printer::get(&s.foreman_db.pool, printer_id).await?;
    let clean = |v: Option<String>| v.filter(|t| !t.trim().is_empty());
    let g = PrinterGcode {
        start: clean(g.start),
        end: clean(g.end),
    };
    let raw = serde_json::to_string(&g).map_err(|e| AppError::Internal(e.to_string()))?;
    repo::setting::set(&s.foreman_db.pool, &gcode_key(printer_id), &raw).await?;
    gcode_view(s, printer_id, None).await
}

async fn printer_macros(s: &AppState, printer_id: i64) -> (String, FirmwareKind, Vec<String>) {
    match crate::api::send::build_snapshot_for(s, printer_id).await {
        Some(snap) => (
            snap.printer.name.clone(),
            snap.printer.firmware.clone(),
            snap.caps.map(|c| c.macros).unwrap_or_default(),
        ),
        None => (String::new(), FirmwareKind::Moonraker, Vec::new()),
    }
}

pub async fn gcode_view(
    s: &AppState,
    printer_id: i64,
    nozzle: Option<f64>,
) -> Result<GcodeView, AppError> {
    let saved = printer_gcode(s, printer_id).await;
    let (name, firmware, macros) = printer_macros(s, printer_id).await;
    let macros = if firmware == FirmwareKind::Moonraker {
        macros
    } else {
        Vec::new()
    };
    let nozzle = match nozzle {
        Some(n) => Some(n),
        None => nozzle_facts(s, printer_id).await.ok().map(|f| f.current),
    };
    let mapping = match nozzle {
        Some(n) => mapping_at(s, printer_id, round_nozzle(n)).await?,
        None => None,
    };
    let (mut preset_start, mut preset_end) = (None, None);
    if let (Some(m), Some(n)) = (&mapping, nozzle) {
        let req = SettingsRequest {
            printer_id: Some(printer_id),
            nozzle: Some(n),
            machine: Some(m.machine_preset.clone()),
            process: m.default_process.clone(),
            filaments: Vec::new(),
            overrides: Map::new(),
        };
        match preset_values(s, &req).await {
            Ok(v) => {
                let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
                preset_start = text("machine_start_gcode");
                preset_end = text("machine_end_gcode");
            }
            Err(e) => warn!(printer_id, "slicer: reading the preset's G-code: {e}"),
        }
    }
    let start = saved.start.clone().or(preset_start.clone());
    let end = saved.end.clone().or(preset_end.clone());
    let fix = |g: &Option<String>| {
        g.as_deref()
            .and_then(|t| foreman_core::klipper_macros::use_printer_macros(t, &macros))
    };
    let called: Vec<String> = [start.as_deref(), end.as_deref()]
        .into_iter()
        .flatten()
        .flat_map(|t| t.split('\n'))
        .filter_map(foreman_core::klipper_macros::command_of)
        .collect();
    let missing = if macros.is_empty() {
        Vec::new()
    } else {
        foreman_core::klipper_macros::missing(&called, &macros)
    };
    Ok(GcodeView {
        fixed_start: fix(&start),
        fixed_end: fix(&end),
        problem: (!missing.is_empty())
            .then(|| foreman_core::klipper_macros::reason(&missing, &name, &macros)),
        saved,
        preset_start,
        preset_end,
        machine: mapping.map(|m| m.machine_preset),
        macros,
    })
}

/// A finished slice for a Klipper printer: calls of a start/end macro the printer
/// names differently (`PRINT_START` on a printer with `START_PRINT`) are renamed
/// to the printer's own in the G-code, parameters kept, so a stock Orca profile
/// prints. Whatever is still missing after that is a warning before Send.
async fn adapt_macros(
    s: &AppState,
    printer_id: Option<i64>,
    gcode: &[PathBuf],
) -> Option<SliceWarning> {
    let printer_id = printer_id?;
    let (name, firmware, macros) = printer_macros(s, printer_id).await;
    if firmware != FirmwareKind::Moonraker || macros.is_empty() {
        return None;
    }
    let files = gcode.to_vec();
    let own = macros.clone();
    let called: Vec<String> = tokio::task::spawn_blocking(move || {
        files
            .iter()
            .flat_map(|f| {
                if let Err(e) = rename_macros_in(f, &own) {
                    warn!("slicer: using the printer's macros in {}: {e}", f.display());
                }
                foreman_core::library::parse::gcode_commands(f).0
            })
            .collect()
    })
    .await
    .ok()?;
    let missing = foreman_core::klipper_macros::missing(&called, &macros);
    (!missing.is_empty()).then(|| {
        let reason = foreman_core::klipper_macros::reason(&missing, &name, &macros);
        SliceWarning {
            class: Some("foreman_missing_macro".into()),
            message: reason.clone(),
            reason,
        }
    })
}

/// The Library's picture of the first part a slice was made from.
fn source_picture(s: &AppState, sources: &Value) -> Option<Vec<u8>> {
    sources
        .as_array()?
        .iter()
        .filter_map(|v| v.get("library_id").and_then(Value::as_i64))
        .find_map(|id| std::fs::read(s.library.thumb_path(id)).ok())
}

/// Each plate's own picture in the first source that is a 3MF project (plate → PNG).
async fn source_plate_pictures(s: &AppState, sources: &Value) -> HashMap<u32, Vec<u8>> {
    let ids: Vec<i64> = sources
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.get("library_id").and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default();
    for id in ids {
        let Ok(path) = s.library.file_path(id).await else {
            continue;
        };
        if !path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".3mf")
        {
            continue;
        }
        let pics = tokio::task::spawn_blocking(move || {
            foreman_core::library::embed::plate_pictures(&path)
        })
        .await
        .unwrap_or_default();
        if !pics.is_empty() {
            return pics;
        }
    }
    HashMap::new()
}

/// N of Orca's `plate_N.gcode`.
fn gcode_plate(path: &std::path::Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("plate_")?
        .strip_suffix(".gcode")?
        .parse()
        .ok()
}

/// Rewrites `path` in place with [`foreman_core::klipper_macros::use_printer_macros`].
pub(crate) fn rename_macros_in(path: &std::path::Path, macros: &[String]) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    if let Some(fixed) = foreman_core::klipper_macros::use_printer_macros(&text, macros) {
        let tmp = path.with_extension("gcode.tmp");
        std::fs::write(&tmp, fixed)?;
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Filament resolution
// ---------------------------------------------------------------------------

/// One filament overlay, ready to write.
struct ResolvedFilament {
    overlay: Overlay,
    /// What it was resolved from, for the job record.
    label: String,
    guessed: bool,
    /// Spoolman filament id (swatch text).
    filament_id: Option<i64>,
    /// The printer slot it was taken from (asked for, or the first slot when the
    /// pick was left to Foreman): Send prints from that slot.
    slot: Option<u32>,
}

/// Generic Orca presets by base material (OrcaFilamentLibrary).
fn generic_for(material: Option<&str>) -> String {
    let m = material.unwrap_or("PLA").to_ascii_uppercase();
    let base = [
        "PETG", "PLA", "ABS", "ASA", "TPU", "PC", "PA", "PVA", "HIPS", "PET",
    ]
    .into_iter()
    .find(|b| {
        m.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == *b)
    })
    .unwrap_or("PLA");
    format!("Generic {base} @System")
}

async fn resolve_filament(
    s: &AppState,
    printer_id: Option<i64>,
    pick: &FilamentPick,
    name: &str,
) -> Result<ResolvedFilament, AppError> {
    // An explicit preset wins.
    if let Some(p) = pick.preset.as_deref().filter(|p| !p.is_empty()) {
        s.slicing.require_preset(PresetKind::Filament, p).await?;
        return Ok(ResolvedFilament {
            overlay: Overlay::on(s.slicing.datadir(), PresetKind::Filament, name, p),
            label: p.to_owned(),
            guessed: false,
            filament_id: None,
            slot: pick.slot,
        });
    }
    let sm = s.tracking.store();
    // Slot → spool (or the tray's own material when no spool is known).
    let mut spool_id = pick.spool_id;
    let mut tray_guess: Option<(Option<String>, Option<String>)> = None;
    let mut slot_used = pick.slot;
    if spool_id.is_none() && pick.filament_id.is_none() {
        let tool = pick.slot.unwrap_or(0);
        if let Some(pid) = printer_id {
            let printer = repo::printer::get(&s.foreman_db.pool, pid).await?;
            let snap = spools::snapshot(&s.driver_manager, &s.tracking, printer).await;
            if let Some(slot) = snap.loaded.iter().find(|l| l.tool == tool) {
                slot_used = Some(tool);
                spool_id = slot.spool_id;
                if spool_id.is_none() {
                    tray_guess = slot
                        .tray
                        .as_ref()
                        .map(|t| (t.material.clone(), t.color.clone()));
                }
            } else if pick.slot.is_some() {
                return Err(AppError::InvalidInput(format!(
                    "The printer has no slot {tool}."
                )));
            }
        }
    }
    let mut colour: Option<String> = None;
    let mut filament_id = pick.filament_id;
    if let (Some(id), Some(sm)) = (spool_id, sm) {
        let spool = spools::spool(sm, id).await?;
        filament_id = Some(spool.filament_id);
        colour = spool.color_hex.clone();
    }
    if let (Some(fid), Some(sm)) = (filament_id, sm) {
        let rows = exports::export_filaments(sm, Some(&[fid])).await?;
        if let Some((row, ex)) = rows.into_iter().next() {
            let (profile, info) = orca_profile(&ex);
            let parent = profile
                .get("inherits")
                .and_then(Value::as_str)
                .unwrap_or(FALLBACK_FILAMENT)
                .to_owned();
            let guessed = !s.slicing.has_preset(PresetKind::Filament, &parent).await
                || !info.notes.is_empty();
            let parent = if s.slicing.has_preset(PresetKind::Filament, &parent).await {
                parent
            } else {
                generic_for(row.material.as_deref())
            };
            let mut o = Overlay::new(PresetKind::Filament, name, &parent);
            if let Value::Object(m) = profile {
                for (k, v) in m {
                    if settings::def(&k).is_some() {
                        o.values.insert(k, v);
                    }
                }
            }
            if let Some(c) = colour.as_deref().filter(|c| !c.is_empty()) {
                o.values.insert(
                    "default_filament_colour".into(),
                    json!([format!(
                        "#{}",
                        c.trim_start_matches('#').to_ascii_uppercase()
                    )]),
                );
            }
            return Ok(ResolvedFilament {
                overlay: o,
                label: format!("{} ({parent})", row.name),
                guessed,
                filament_id: Some(fid),
                slot: slot_used,
            });
        }
    }
    // No record: the tray's material, else Generic PLA. Marked guessed.
    let (material, tray_colour) = tray_guess.unwrap_or((None, None));
    let parent = generic_for(material.as_deref());
    let mut o = Overlay::new(PresetKind::Filament, name, &parent);
    if let Some(c) = tray_colour.filter(|c| c.len() >= 6) {
        o.values.insert(
            "default_filament_colour".into(),
            json!([format!(
                "#{}",
                &c.trim_start_matches('#')[..6].to_ascii_uppercase()
            )]),
        );
    }
    Ok(ResolvedFilament {
        overlay: o,
        label: parent,
        guessed: true,
        filament_id,
        slot: slot_used,
    })
}

// ---------------------------------------------------------------------------
// Presets for one run
// ---------------------------------------------------------------------------

struct RunPresets {
    machine: PathBuf,
    process: PathBuf,
    filaments: Vec<PathBuf>,
    machine_name: String,
    process_name: String,
    filament_labels: Vec<String>,
    guessed: Vec<String>,
    filament_ids: Vec<Option<i64>>,
    /// Each filament's colour ("#0A2989"), written into the result (Orca's command
    /// line keeps its own default colour there).
    colours: Vec<Option<String>>,
    /// The printer slot each filament was taken from.
    slots: Vec<Option<u32>>,
    firmware: Option<FirmwareKind>,
    nozzle: Option<f64>,
    installed: Option<f64>,
    /// Every overlay written (removed after the run).
    written: Vec<PathBuf>,
}

impl RunPresets {
    fn remove(&self) {
        // Developers: FOREMAN_ORCA_DEBUG keeps a job's presets, to rerun Orca by hand.
        if std::env::var_os("FOREMAN_ORCA_DEBUG").is_some() {
            return;
        }
        for p in &self.written {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Machine and process from the request or the printer's mapping.
struct Picked {
    machine: String,
    process: String,
    firmware: Option<FirmwareKind>,
    /// The nozzle sliced for, and the one the printer reports fitted.
    nozzle: Option<f64>,
    installed: Option<f64>,
}

async fn pick_presets(
    s: &AppState,
    printer_id: Option<i64>,
    nozzle: Option<f64>,
    machine: Option<&str>,
    process: Option<&str>,
    swatch: bool,
) -> Result<Picked, AppError> {
    let (mapping, nozzle, installed) = match printer_id {
        Some(id) => {
            let facts = nozzle_facts(s, id).await?;
            let n = nozzle.map(round_nozzle).unwrap_or(facts.current);
            (mapping_at(s, id, n).await?, Some(n), facts.installed)
        }
        None => (None, nozzle.map(round_nozzle), None),
    };
    let firmware = match printer_id {
        Some(id) => Some(repo::printer::get(&s.foreman_db.pool, id).await?.firmware),
        None => None,
    };
    let machine = match (machine, &mapping) {
        (Some(m), _) => m.to_owned(),
        (None, Some(m)) => m.machine_preset.clone(),
        (None, None) => {
            return Err(AppError::InvalidInput(match nozzle.filter(|_| printer_id.is_some()) {
                Some(n) => format!(
                    "This printer has no slicing profile for a {n} mm nozzle yet: set it up in Settings → Slicer."
                ),
                None => "Pick a machine preset, or set up slicing for this printer first.".into(),
            }))
        }
    };
    let from_mapping = mapping.as_ref().and_then(|m| {
        if swatch {
            m.swatch_process.clone().or(m.default_process.clone())
        } else {
            m.default_process.clone()
        }
    });
    let process = match process.map(str::to_owned).or(from_mapping) {
        Some(p) => p,
        None => {
            let all = s.slicing.presets().await;
            let procs: Vec<&PresetEntry> = all
                .iter()
                .filter(|p| p.kind == PresetKind::Process)
                .collect();
            let ms: Vec<&PresetEntry> = all
                .iter()
                .filter(|p| p.kind == PresetKind::Machine)
                .collect();
            default_process(&machine, &ms, &procs).ok_or_else(|| {
                AppError::InvalidInput(format!("No process preset fits \"{machine}\"."))
            })?
        }
    };
    if let Some(m) = &mapping {
        if machine == m.machine_preset
            && !m.allowed_processes.is_empty()
            && !m.allowed_processes.contains(&process)
        {
            return Err(AppError::InvalidInput(format!(
                "\"{process}\" is not one of this printer's processes."
            )));
        }
    }
    s.slicing
        .require_preset(PresetKind::Machine, &machine)
        .await?;
    s.slicing
        .require_preset(PresetKind::Process, &process)
        .await?;
    Ok(Picked {
        nozzle: presets::nozzle_of(&machine).map(round_nozzle).or(nozzle),
        machine,
        process,
        firmware,
        installed,
    })
}

/// Write the run's overlays: base presets are never touched. The printer's own
/// start/end G-code (Settings › Slicing) goes into the machine overlay.
async fn write_presets(
    s: &AppState,
    tag: &str,
    req: &SettingsRequest,
    swatch: bool,
) -> Result<RunPresets, AppError> {
    write_presets_with(s, tag, req, swatch, true).await
}

/// The machine/process values Orca resolves for `req`, without the printer's own
/// start/end G-code: what the preset itself says.
async fn preset_values(
    s: &AppState,
    req: &SettingsRequest,
) -> Result<Map<String, Value>, AppError> {
    let backend = s.slicing.backend().await?;
    let tag = format!("gcode-{}", new_id());
    let dir = s.slicing.work.join(&tag);
    std::fs::create_dir_all(&dir).map_err(io)?;
    let presets = match write_presets_with(s, &tag, req, false, false).await {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let r = backend
        .export_settings(&dir, &presets.machine, &presets.process, &presets.filaments)
        .await;
    presets.remove();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

async fn write_presets_with(
    s: &AppState,
    tag: &str,
    req: &SettingsRequest,
    swatch: bool,
    own_gcode: bool,
) -> Result<RunPresets, AppError> {
    let printer_id = req.printer_id;
    let (machine, process) = (req.machine.as_deref(), req.process.as_deref());
    let picks = &req.filaments[..];
    let split = settings::split_overrides(&req.overrides)?;
    let get = |k: PresetKind| {
        split
            .iter()
            .find(|(kind, _)| *kind == k)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    };
    let picked = pick_presets(s, printer_id, req.nozzle, machine, process, swatch).await?;
    let (machine_name, process_name, firmware) = (
        picked.machine.clone(),
        picked.process.clone(),
        picked.firmware.clone(),
    );
    let dd = s.slicing.datadir();
    let mut written = Vec::new();
    let mut m = Overlay::on(
        dd,
        PresetKind::Machine,
        &format!("slice-{tag}-machine"),
        &machine_name,
    );
    if let Some(id) = printer_id.filter(|_| own_gcode) {
        let g = printer_gcode(s, id).await;
        if let Some(v) = g.start {
            m.values
                .insert("machine_start_gcode".into(), Value::String(v));
        }
        if let Some(v) = g.end {
            m.values
                .insert("machine_end_gcode".into(), Value::String(v));
        }
    }
    m.values.extend(get(PresetKind::Machine));
    let mpath = m.write(dd, FOREMAN_USER)?;
    written.push(mpath.clone());
    let mut p = Overlay::on(
        dd,
        PresetKind::Process,
        &format!("slice-{tag}-process"),
        &process_name,
    );
    p.values.extend(get(PresetKind::Process));
    let ppath = p.write(dd, FOREMAN_USER)?;
    written.push(ppath.clone());

    let default_pick = [FilamentPick::default()];
    let picks = if picks.is_empty() {
        &default_pick[..]
    } else {
        picks
    };
    let mut filaments = Vec::new();
    let mut labels = Vec::new();
    let mut guessed = Vec::new();
    let mut ids = Vec::new();
    let mut colours = Vec::new();
    let mut slots = Vec::new();
    let foverrides = get(PresetKind::Filament);
    for (i, pick) in picks.iter().enumerate() {
        let name = format!("slice-{tag}-filament-{}", i + 1);
        let mut r = match resolve_filament(s, printer_id, pick, &name).await {
            Ok(r) => r,
            Err(e) => {
                for w in &written {
                    let _ = std::fs::remove_file(w);
                }
                return Err(e);
            }
        };
        r.overlay.values.extend(foverrides.clone());
        let path = r.overlay.write(dd, FOREMAN_USER)?;
        written.push(path.clone());
        filaments.push(path);
        if r.guessed {
            guessed.push(r.label.clone());
        }
        labels.push(r.label);
        ids.push(r.filament_id);
        colours.push(
            r.overlay
                .values
                .get("default_filament_colour")
                .and_then(|v| v.get(0).or(Some(v)))
                .and_then(Value::as_str)
                .map(str::to_owned),
        );
        slots.push(r.slot);
    }
    Ok(RunPresets {
        machine: mpath,
        process: ppath,
        filaments,
        machine_name,
        process_name,
        filament_labels: labels,
        guessed,
        filament_ids: ids,
        colours,
        slots,
        firmware,
        nozzle: picked.nozzle,
        installed: picked.installed,
        written,
    })
}

// ---------------------------------------------------------------------------
// Slicing
// ---------------------------------------------------------------------------

fn stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for ext in [".gcode.3mf", ".3mf", ".stl", ".obj", ".step", ".stp"] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    name.to_owned()
}

/// Copy the parts into the job folder, baking per-part ground faces.
async fn stage_models(
    s: &AppState,
    dir: &Path,
    parts: &[SlicePart],
) -> Result<(Vec<PathBuf>, Option<Ground>, Vec<Value>, String), AppError> {
    if parts.is_empty() {
        return Err(AppError::InvalidInput("Add at least one part.".into()));
    }
    let models = dir.join("models");
    std::fs::create_dir_all(&models).map_err(io)?;
    let mut out = Vec::new();
    let mut sources = Vec::new();
    let mut orca_ground = None;
    let mut first_name = String::new();
    for (i, part) in parts.iter().enumerate() {
        if part.copies == 0 || part.copies > 500 {
            return Err(AppError::InvalidInput("Copies must be 1–500.".into()));
        }
        let entry = s.library.get(part.library_id).await?;
        let src = s.library.file_path(part.library_id).await?;
        if first_name.is_empty() {
            first_name = stem(&entry.name);
        }
        let lower = entry.name.to_ascii_lowercase();
        if !(lower.ends_with(".stl") || lower.ends_with(".3mf") || lower.ends_with(".obj"))
            || lower.ends_with(".gcode.3mf")
        {
            return Err(AppError::InvalidInput(format!(
                "\"{}\" is not a model (STL, 3MF or OBJ).",
                entry.name
            )));
        }
        let ext = lower.rsplit('.').next().unwrap_or("stl");
        let model_only = part.model_only && ext == "3mf";
        let dest = models.join(format!(
            "{:02}-{}.{}",
            i + 1,
            presets::safe_name(&stem(&entry.name)),
            if model_only { "stl" } else { ext }
        ));
        if model_only {
            if part.ground.is_some() {
                return Err(AppError::InvalidInput(
                    "Slicing only the model keeps the project's own placement; no bed face.".into(),
                ));
            }
            let (src2, dest2, plate) = (src.clone(), dest.clone(), part.plate);
            tokio::task::spawn_blocking(move || {
                let (tris, _) = foreman_core::library::model::plate_triangles(&src2, plate)?;
                let mut m = Mesh { tris };
                // On the bed, as the project lays the plate out.
                let (lo, _) = m.bbox();
                for t in &mut m.tris {
                    for v in t.iter_mut() {
                        v[2] -= lo[2];
                    }
                }
                m.write(&dest2)
            })
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;
            sources.push(json!({
                "library_id": part.library_id,
                "name": entry.name,
                "hash": entry.hash,
                "copies": part.copies,
                "filament": part.filament,
                "ground": null,
                "model_only": true,
                "plate": part.plate,
            }));
            out.push(dest);
            continue;
        }
        match &part.ground {
            Some(Ground::Normal { normal }) => {
                if ext != "stl" {
                    return Err(AppError::InvalidInput(format!(
                        "Picking the bed face works on STL files; \"{}\" is not one.",
                        entry.name
                    )));
                }
                let (src2, dest2, n) = (src.clone(), dest.clone(), *normal);
                tokio::task::spawn_blocking(move || {
                    let mut m = Mesh::read(&src2)?;
                    m.ground(n)?;
                    m.write(&dest2)
                })
                .await
                .map_err(|e| AppError::Internal(e.to_string()))??;
            }
            Some(g) => {
                if parts.len() > 1 {
                    return Err(AppError::InvalidInput(
                        "With several parts, give each bed face as a normal.".into(),
                    ));
                }
                orca_ground = Some(g.clone());
                tokio::fs::copy(&src, &dest).await.map_err(io)?;
            }
            None => {
                tokio::fs::copy(&src, &dest).await.map_err(io)?;
            }
        }
        if ext == "3mf" && !model_only {
            // The job's copy only: OrcaSlicer 2.5.3 aborts on some settings newer Bambu
            // Studio saves in another shape (see fix_project_for_orca).
            let dest2 = dest.clone();
            match tokio::task::spawn_blocking(move || {
                foreman_core::library::embed::fix_project_for_orca(&dest2)
            })
            .await
            {
                Ok(Err(e)) => tracing::warn!("slicer: could not tidy {}: {e}", entry.name),
                Err(e) => tracing::warn!("slicer: could not tidy {}: {e}", entry.name),
                Ok(Ok(_)) => {}
            }
        }
        sources.push(json!({
            "library_id": part.library_id,
            "name": entry.name,
            "hash": entry.hash,
            "copies": part.copies,
            "filament": part.filament,
            "ground": part.ground,
        }));
        out.push(dest);
    }
    Ok((out, orca_ground, sources, first_name))
}

/// Queue a slice; returns at once with the queued job.
/// "Sliced for 0.6 mm; the printer has 0.4 mm fitted."
pub(crate) fn nozzle_warning(nozzle: Option<f64>, installed: Option<f64>) -> Option<SliceWarning> {
    let (n, i) = (nozzle?, installed?);
    ((n - i).abs() > 0.001).then(|| SliceWarning {
        class: Some("nozzle_not_fitted".into()),
        message: format!("Sliced for a {n} mm nozzle; the printer reports {i} mm."),
        reason: format!(
            "Sliced for a {n} mm nozzle, but the printer has a {i} mm nozzle fitted. Send will refuse it until you swap the nozzle."
        ),
    })
}

pub async fn start(s: &AppState, req: SliceRequest) -> Result<SliceJobInfo, AppError> {
    let info = start_inner(s, req, None).await?;
    if let (Some(p), Some(n)) = (info.printer_id, info.nozzle) {
        repo::slicer::set_last_nozzle(&s.foreman_db.pool, p, n).await?;
    }
    Ok(info)
}

async fn start_inner(
    s: &AppState,
    req: SliceRequest,
    auto_save: Option<(String, Option<String>)>,
) -> Result<SliceJobInfo, AppError> {
    let backend = s.slicing.backend().await?;
    let nfil = req.filaments.len().max(1) as u32;
    if let Some(p) = req
        .parts
        .iter()
        .find(|p| p.filament == 0 || p.filament > nfil)
    {
        return Err(AppError::InvalidInput(format!(
            "Part {} uses filament {}, but the slice has {nfil}.",
            p.library_id, p.filament
        )));
    }
    let id = new_id();
    let dir = s.slicing.work.join(&id);
    std::fs::create_dir_all(&dir).map_err(io)?;
    let staged = stage_models(s, &dir, &req.parts).await;
    let (models, ground, sources, first_name) = match staged {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let preset_req = SettingsRequest {
        printer_id: req.printer_id,
        nozzle: req.nozzle,
        machine: req.machine.clone(),
        process: req.process.clone(),
        filaments: req.filaments.clone(),
        overrides: req.overrides.clone(),
    };
    let presets = match write_presets(s, &id, &preset_req, auto_save.is_some()).await {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let base = presets::safe_name(
        req.name
            .as_deref()
            .map(stem)
            .as_deref()
            .unwrap_or(&first_name),
    );
    let base = if base.is_empty() {
        "slice".to_owned()
    } else {
        base
    };
    let baked = req
        .parts
        .iter()
        .any(|p| matches!(p.ground, Some(Ground::Normal { .. })));
    let spec = SliceSpec {
        job_dir: dir.clone(),
        models,
        machine: presets.machine.clone(),
        process: presets.process.clone(),
        filaments: presets.filaments.clone(),
        filament_of: req.parts.iter().map(|p| p.filament).collect(),
        copies: req.parts.iter().map(|p| p.copies).collect(),
        arrange: req.arrange,
        orient: req.orient && !baked && ground.is_none(),
        align_to_y: Some(false),
        ground,
        output_name: format!("{base}.gcode.3mf"),
        plate: req.plate.unwrap_or(0),
        timeout: SLICE_TIMEOUT,
    };
    let info = SliceJobInfo {
        id: id.clone(),
        state: SliceState::Queued,
        printer_id: req.printer_id,
        name: spec.output_name.clone(),
        swatch: auto_save.is_some(),
        progress: None,
        error: None,
        plates: Vec::new(),
        refused: Vec::new(),
        warnings: nozzle_warning(presets.nozzle, presets.installed)
            .into_iter()
            .collect(),
        machine: presets.machine_name.clone(),
        process: presets.process_name.clone(),
        filaments: presets.filament_labels.clone(),
        nozzle: presets.nozzle,
        guessed: presets.guessed.clone(),
        saved_entry_id: None,
        saved_entry_ids: Vec::new(),
        saved_format: None,
        created_at: now(),
        finished_at: None,
    };
    // A swatch made with one spool is for that spool: Send asks for it by name.
    // Made by Make swatch, or a swatch model sliced in the Slicer (Edit in Slicer).
    let swatch_models = !sources.is_empty()
        && sources.iter().all(|v| {
            v.get("name")
                .and_then(|n| n.as_str())
                .and_then(foreman_core::library::swatches::swatch_filament_of)
                .is_some()
        });
    let swatch_spool = match (
        auto_save.as_ref().is_some_and(|(f, _)| f == SWATCH_FOLDER) || swatch_models,
        req.filaments.first().and_then(|p| p.spool_id),
        s.tracking.store(),
    ) {
        (true, Some(id), Some(sm)) => match spools::spool(sm, id).await {
            Ok(sp) => json!({ "id": id, "name": sp.label() }),
            Err(_) => json!({ "id": id, "name": format!("spool #{id}") }),
        },
        (true, Some(id), None) => json!({ "id": id, "name": format!("spool #{id}") }),
        _ => Value::Null,
    };
    let settings = json!({
        "swatch_spool": swatch_spool,
        "machine": presets.machine_name,
        "process": presets.process_name,
        "filaments": presets.filament_labels,
        "filament_ids": presets.filament_ids,
        "slots": presets.slots,
        "picks": req.filaments,
        "overrides": req.overrides,
        "arrange": req.arrange,
        "orient": req.orient,
        "orca": s.slicing.status.read().await.version,
    });
    let cancel = CancellationToken::new();
    s.slicing.jobs.lock().await.insert(
        id.clone(),
        Job {
            info: info.clone(),
            cancel: cancel.clone(),
            dir,
            outcome: None,
            sources: Value::Array(sources),
            settings,
            firmware: presets.firmware.clone(),
        },
    );
    let _ = s.bus_tx.send(ServerEvent::SliceJob { job: info.clone() });
    let state = s.clone();
    let model_only = req.parts.iter().any(|p| p.model_only);
    tokio::spawn(async move {
        run_job(
            &state, &id, backend, spec, presets, cancel, auto_save, model_only,
        )
        .await;
    });
    Ok(info)
}

/// Shown with a slice made from a 3MF's geometry only.
const MODEL_ONLY_NOTE: &str = "Sliced the model only, with the settings picked here: the 3MF project's own settings, colour painting, modifiers and other plates were left behind.";

#[allow(clippy::too_many_arguments)]
async fn run_job(
    s: &AppState,
    id: &str,
    backend: Arc<dyn SlicerBackend>,
    spec: SliceSpec,
    presets: RunPresets,
    cancel: CancellationToken,
    auto_save: Option<(String, Option<String>)>,
    model_only: bool,
) {
    let sl = &s.slicing;
    let permit = tokio::select! {
        p = sl.slot.acquire() => p.ok(),
        _ = cancel.cancelled() => None,
    };
    let Some(_permit) = permit else {
        presets.remove();
        return;
    };
    if cancel.is_cancelled() {
        presets.remove();
        return;
    }
    sl.update(id, |j| j.info.state = SliceState::Slicing).await;
    let colours = presets.colours.clone();
    // Progress: forward changes only (Orca repeats itself).
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel();
    let forward = {
        let id = id.to_owned();
        let state = s.clone();
        tokio::spawn(async move {
            let mut last: Option<(u32, String)> = None;
            while let Some(p) = prx.recv().await {
                let p: foreman_core::slicer::SliceProgress = p;
                let key = (p.percent, p.message.clone());
                if last.as_ref() == Some(&key) {
                    continue;
                }
                last = Some(key);
                state
                    .slicing
                    .update(&id, |j| j.info.progress = Some(p))
                    .await;
            }
        })
    };
    let cb = move |p| {
        let _ = ptx.send(p);
    };
    let mut result = backend.slice(&spec, &cb, cancel.clone()).await;
    // Every plate of a project, refused for one plate's filament mix: the plates that
    // slice are sliced one by one and put back together; the others are listed.
    let mut refused = Vec::new();
    if let Err(e) = &result {
        if !cancel.is_cancelled()
            && spec.plate == 0
            && temp_mix(&e.to_string())
            && one_project(&spec)
        {
            info!(
                job = id,
                "slicer: a plate's filaments are refused, slicing plate by plate"
            );
            match plate_by_plate(&*backend, &spec, &cb, &cancel).await {
                Ok((outcome, r)) => {
                    result = Ok(outcome);
                    refused = r;
                }
                Err(e2) => warn!(job = id, "slicer: plate by plate gave nothing: {e2}"),
            }
        }
    }
    drop(cb);
    let _ = forward.await;
    presets.remove();
    match result {
        Ok(outcome) => {
            let plates = outcome.plates.clone();
            let mut warnings = outcome.result.warnings.clone();
            if model_only {
                warnings.push(SliceWarning {
                    class: Some("foreman_model_only".into()),
                    message: MODEL_ONLY_NOTE.into(),
                    reason: MODEL_ONLY_NOTE.into(),
                });
            }
            let printer_id = sl.job(id).await.ok().and_then(|j| j.printer_id);
            if let Some(w) = adapt_macros(s, printer_id, &outcome.gcode).await {
                warnings.push(w);
            }
            // The spool's colour, not Orca's default: a Bambu (and Send) match on it.
            let file = outcome.three_mf.clone();
            let colours = colours.clone();
            match tokio::task::spawn_blocking(move || {
                foreman_core::library::embed::set_3mf_filament_colours(&file, &colours)
            })
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => warn!(job = id, "slicer: filament colours not written: {e}"),
                Err(e) => warn!(job = id, "slicer: filament colours not written: {e}"),
            }
            sl.update(id, |j| {
                j.info.state = SliceState::Done;
                j.info.plates = plates;
                j.info.refused = refused;
                j.info.warnings.extend(warnings);
                j.info.finished_at = Some(now());
                j.outcome = Some(outcome);
            })
            .await;
            if let Some((folder, format)) = auto_save {
                let req = SaveRequest {
                    format,
                    folder: Some(folder),
                };
                if let Err(e) = save(s, id, req).await {
                    warn!("slicer: saving swatch {id}: {e}");
                    sl.update(id, |j| j.info.error = Some(format!("Not saved: {e}")))
                        .await;
                }
            }
        }
        Err(e) => {
            let cancelled = cancel.is_cancelled();
            let msg = e.to_string();
            info!(
                job = id,
                cancelled, "slicer: slice ended without a result: {msg}"
            );
            sl.update(id, |j| {
                j.info.state = if cancelled {
                    SliceState::Cancelled
                } else {
                    SliceState::Failed
                };
                j.info.error = (!cancelled).then_some(msg);
                j.info.finished_at = Some(now());
            })
            .await;
        }
    }
}

/// Orca's refusal of filaments too far apart in temperature on one plate (code -62).
fn temp_mix(error: &str) -> bool {
    error.contains("(code -62)")
}

/// The slice is one 3MF project (its own plates), not loose models.
fn one_project(spec: &SliceSpec) -> bool {
    spec.models.len() == 1
        && spec.models[0]
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("3mf"))
}

/// Orca's message without the error kind ("invalid input: ").
fn plain_error(e: &AppError) -> String {
    let t = e.to_string();
    t.strip_prefix("invalid input: ")
        .map(str::to_owned)
        .unwrap_or(t)
}

/// Slices each plate of the project on its own (`--slice N`, each in its own folder) and
/// merges the ones that worked into the job's `out/` as one every-plate result.
async fn plate_by_plate(
    backend: &dyn SlicerBackend,
    spec: &SliceSpec,
    progress: &(dyn Fn(foreman_core::slicer::SliceProgress) + Send + Sync),
    cancel: &CancellationToken,
) -> Result<(SliceOutcome, Vec<RefusedPlate>), AppError> {
    let model = spec.models[0].clone();
    let plates =
        tokio::task::spawn_blocking(move || foreman_core::library::model::project_plates(&model))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;
    let mut done: Vec<(u32, SliceOutcome)> = Vec::new();
    let mut refused = Vec::new();
    for n in plates {
        if cancel.is_cancelled() {
            return Err(AppError::InvalidInput("cancelled".into()));
        }
        let mut one = spec.clone();
        one.plate = n;
        one.job_dir = spec.job_dir.join(format!("plate-{n}"));
        std::fs::create_dir_all(&one.job_dir).map_err(|e| AppError::Internal(e.to_string()))?;
        match backend.slice(&one, progress, cancel.clone()).await {
            Ok(o) => done.push((n, o)),
            Err(e) => refused.push(RefusedPlate {
                index: n,
                reason: plain_error(&e),
            }),
        }
    }
    if done.is_empty() {
        return Err(AppError::InvalidInput("no plate could be sliced".into()));
    }
    let out = spec.job_dir.join("out");
    let dest = out.join(&spec.output_name);
    let parts: Vec<(u32, PathBuf)> = done.iter().map(|(n, o)| (*n, o.three_mf.clone())).collect();
    let copies: Vec<PathBuf> = done
        .iter()
        .flat_map(|(n, o)| {
            let dir = o
                .three_mf
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            [
                dir.join(format!("plate_{n}.gcode")),
                dir.join(format!("plate_{n}.statistics.json")),
            ]
        })
        .collect();
    let (out2, dest2) = (out.clone(), dest.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&out2).map_err(|e| e.to_string())?;
        for f in copies.iter().filter(|f| f.is_file()) {
            if let Some(name) = f.file_name() {
                std::fs::copy(f, out2.join(name)).map_err(|e| e.to_string())?;
            }
        }
        foreman_core::slicer::merge::merge_plates(&parts, &dest2)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
    .map_err(|e| AppError::Internal(format!("merging the plates: {e}")))?;
    let mut result = done[0].1.result.clone();
    result.plates = done
        .iter()
        .flat_map(|(_, o)| o.result.plates.clone())
        .collect();
    // Each run repeats the project's own warnings: keep one of each.
    result.warnings = Vec::new();
    for w in done.iter().flat_map(|(_, o)| o.result.warnings.iter()) {
        if !result.warnings.contains(w) {
            result.warnings.push(w.clone());
        }
    }
    let outcome = SliceOutcome {
        result,
        plates: foreman_core::slicer::output::read_all_stats(&out),
        three_mf: dest,
        gcode: foreman_core::slicer::output::plate_files(&out, ".gcode")
            .into_iter()
            .map(|(_, p)| p)
            .collect(),
    };
    Ok((outcome, refused))
}

/// A printer name as one Library folder name (no slashes, no dot names).
fn folder_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    s.trim().trim_matches('.').trim().to_owned()
}

/// Save a finished slice to the Library and link it to its sources and settings.
pub async fn save(s: &AppState, id: &str, req: SaveRequest) -> Result<SliceJobInfo, AppError> {
    let (outcome, info, sources, settings, firmware, dir) = {
        let jobs = s.slicing.jobs.lock().await;
        let j = jobs
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))?;
        if j.info.state == SliceState::Saved {
            return Ok(j.info.clone());
        }
        let out = j
            .outcome
            .clone()
            .filter(|_| j.info.state == SliceState::Done)
            .ok_or_else(|| AppError::InvalidInput("Only a finished slice can be saved.".into()))?;
        (
            out,
            j.info.clone(),
            j.sources.clone(),
            j.settings.clone(),
            j.firmware.clone(),
            j.dir.clone(),
        )
    };
    let format = match req.format.as_deref() {
        Some("3mf") => "3mf",
        Some("gcode") => "gcode",
        Some(other) => {
            return Err(AppError::InvalidInput(format!(
                "Unknown format \"{other}\" (3mf or gcode)."
            )))
        }
        None if firmware == Some(FirmwareKind::Bambu) || firmware.is_none() => "3mf",
        None => "gcode",
    };
    // Each printer's slices in their own folder: Sliced/<printer>/ (swatches in
    // Sliced/<printer>/Swatches).
    let printer_dir = match info.printer_id {
        Some(pid) => repo::printer::get(&s.foreman_db.pool, pid)
            .await
            .ok()
            .map(|p| folder_name(&p.name))
            .filter(|n| !n.is_empty()),
        None => None,
    };
    let folder = match (req.folder, &printer_dir) {
        (Some(f), Some(p)) if f == SWATCH_FOLDER => format!("{SLICED_FOLDER}/{p}/Swatches"),
        (Some(f), _) => f,
        (None, Some(p)) => format!("{SLICED_FOLDER}/{p}"),
        (None, None) => SLICED_FOLDER.to_owned(),
    };
    let base = stem(&info.name);
    // Library moves files in: hand it copies so the pending result stays whole.
    let stage = dir.join("save");
    std::fs::create_dir_all(&stage).map_err(io)?;
    // Each file with the plate it holds (None: a 3MF with all of them).
    let mut files: Vec<(PathBuf, String, Option<u32>)> = Vec::new();
    if format == "3mf" {
        let p = stage.join(&info.name);
        tokio::fs::copy(&outcome.three_mf, &p).await.map_err(io)?;
        files.push((p, info.name.clone(), None));
    } else {
        let many = outcome.gcode.len() > 1;
        for (i, g) in outcome.gcode.iter().enumerate() {
            // Orca's `plate_N.gcode`: N is the project's plate (plates it refused are gaps).
            let plate = gcode_plate(g).unwrap_or(i as u32 + 1);
            let name = if many {
                format!("{base}-plate{plate}.gcode")
            } else {
                format!("{base}.gcode")
            };
            let p = stage.join(&name);
            tokio::fs::copy(g, &p).await.map_err(io)?;
            files.push((p, name, Some(plate)));
        }
    }
    // Orca's command line renders no preview: each plate gets the project's own picture
    // of that plate, else the first part's picture.
    let fallback = source_picture(s, &sources);
    let pictures = Arc::new(source_plate_pictures(s, &sources).await);
    if fallback.is_some() || !pictures.is_empty() {
        for (p, _, plate) in &files {
            let (p, plate, pictures, fallback) =
                (p.clone(), *plate, pictures.clone(), fallback.clone());
            let done = tokio::task::spawn_blocking(move || {
                if format == "3mf" {
                    foreman_core::library::embed::add_3mf_thumbnails(
                        &p,
                        &pictures,
                        fallback.as_deref(),
                    )
                } else {
                    match plate.and_then(|n| pictures.get(&n)).or(fallback.as_ref()) {
                        Some(png) => foreman_core::library::embed::add_gcode_thumbnail(&p, png)
                            .map_err(|e| e.to_string()),
                        None => Ok(false),
                    }
                }
            })
            .await;
            if let Ok(Err(e)) = done {
                warn!("slicer: adding a preview to {id}: {e}");
            }
        }
    }
    let mut saved = Vec::new();
    for (p, name, _) in files {
        let entry = s.library.add_file(&folder, &name, &p).await?;
        repo::slicer::record_output(
            &s.foreman_db.pool,
            entry.id,
            info.printer_id,
            &sources,
            &settings,
        )
        .await?;
        saved.push(entry.id);
    }
    let _ = std::fs::remove_dir_all(&stage);
    s.slicing
        .update(id, |j| {
            j.info.state = SliceState::Saved;
            j.info.saved_entry_id = saved.first().copied();
            j.info.saved_entry_ids = saved;
            j.info.saved_format = Some(format.to_owned());
        })
        .await
        .ok_or_else(|| AppError::NotFound(format!("slice job {id}")))
}

// ---------------------------------------------------------------------------
// Queue every plate
// ---------------------------------------------------------------------------

/// `POST /api/slicing/jobs/{id}/queue-plates`: every plate of a slice as its own print.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QueuePlatesRequest {
    /// A printer's queue; null = the fleet queue.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// Make a Project whose rows are the plates, each tracked on its own, and put
    /// its prints on the fleet queue.
    #[serde(default)]
    pub as_project: bool,
    /// The file swaps filament by hand (M600); queue it anyway.
    #[serde(default)]
    pub accept_manual_swaps: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QueuePlatesResult {
    pub queued: u32,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// The saved slice (saved first if it wasn't).
    pub job: SliceJobInfo,
}

/// One print of a saved slice: a Library file and, for a `.gcode.3mf`, its plate.
#[derive(Debug, Clone, PartialEq)]
pub struct PlatePrint {
    pub file_id: i64,
    pub plate: Option<u32>,
    pub name: String,
}

/// The prints a saved slice makes: one `.gcode.3mf` printed once per plate, or one
/// G-code file per plate.
pub fn plate_prints(info: &SliceJobInfo) -> Vec<PlatePrint> {
    let base = stem(&info.name);
    let indexes: Vec<u32> = if info.plates.is_empty() {
        vec![1]
    } else {
        info.plates.iter().map(|p| p.index).collect()
    };
    let named = |n: u32| {
        if indexes.len() > 1 {
            format!("{base} · plate {n}")
        } else {
            base.clone()
        }
    };
    if info.saved_format.as_deref() == Some("gcode") {
        info.saved_entry_ids
            .iter()
            .zip(&indexes)
            .map(|(id, n)| PlatePrint {
                file_id: *id,
                plate: None,
                name: named(*n),
            })
            .collect()
    } else {
        let Some(id) = info
            .saved_entry_ids
            .first()
            .copied()
            .or(info.saved_entry_id)
        else {
            return Vec::new();
        };
        indexes
            .iter()
            .map(|n| PlatePrint {
                file_id: id,
                plate: Some(*n),
                name: named(*n),
            })
            .collect()
    }
}

pub async fn queue_plates(
    s: &AppState,
    id: &str,
    req: QueuePlatesRequest,
    user: &str,
) -> Result<QueuePlatesResult, AppError> {
    let mut info = s.slicing.job(id).await?;
    if info.state != SliceState::Saved {
        info = save(s, id, SaveRequest::default()).await?;
    }
    let prints = plate_prints(&info);
    if prints.is_empty() {
        return Err(AppError::InvalidInput(
            "The slice has no saved file to queue.".into(),
        ));
    }
    if !req.accept_manual_swaps {
        if let Some(n) = crate::projects::manual_swap_colours(s, prints[0].file_id).await {
            return Err(AppError::InvalidInput(format!(
                "{} changes filament by hand ({n} colours, M600): someone has to change filament during each print. Queue again and accept that.",
                info.name
            )));
        }
    }
    let pool = &s.foreman_db.pool;
    if req.as_project {
        // One colour slot per filament of the slice; each plate uses the ones it needs.
        let mut slots: Vec<repo::project::NewSlot> = Vec::new();
        let mut plates = Vec::new();
        for p in &prints {
            let meta = s
                .library
                .meta(p.file_id)
                .await?
                .map(|m| m.for_plate(p.plate))
                .unwrap_or_default();
            let mut tools = Vec::new();
            for f in &meta.slots {
                let key = format!("FILAMENT {}", f.index + 1);
                if !slots.iter().any(|(k, ..)| *k == key) {
                    let hex = f
                        .colour
                        .as_deref()
                        .map(|c| {
                            c.trim_start_matches('#')
                                .chars()
                                .take(6)
                                .collect::<String>()
                        })
                        .filter(|c| c.len() == 6);
                    slots.push((key.clone(), Some(f.label.clone()), hex, None));
                }
                tools.push(foreman_core::projects::ToolSlot {
                    tool: f.index,
                    slot: key,
                });
            }
            plates.push(repo::project::NewPlate {
                name: p.name.clone(),
                file_id: p.file_id,
                plate: p.plate,
                copies: 1,
                tools,
            });
        }
        slots.sort_by(|a, b| a.0.cmp(&b.0));
        let name = stem(&info.name);
        let project_id = repo::project::create_project(
            pool,
            &repo::project::NewProject {
                name: &name,
                template_id: None,
                template_name: None,
                sets: 1,
                due_date: None,
                slots,
                plates,
            },
        )
        .await?;
        let queued = crate::projects::print_all_remaining(s, project_id, user).await?;
        info!(
            job = id,
            project = project_id,
            queued,
            "slice plates: project queued"
        );
        return Ok(QueuePlatesResult {
            queued,
            project_id: Some(project_id),
            job: info,
        });
    }
    let mut queued = 0;
    for p in &prints {
        crate::api::queue::enqueue_plate(
            s,
            p.file_id,
            p.plate,
            req.printer_id,
            QueueSource::Slicer,
            user,
        )
        .await?;
        queued += 1;
    }
    info!(job = id, queued, printer_id = ?req.printer_id, "slice plates queued");
    Ok(QueuePlatesResult {
        queued,
        project_id: None,
        job: info,
    })
}

// ---------------------------------------------------------------------------
// Settings, inspect, swatch
// ---------------------------------------------------------------------------

/// The merged settings a slice would use, as key/value rows.
pub async fn settings_for(
    s: &AppState,
    req: SettingsRequest,
) -> Result<Vec<SettingValue>, AppError> {
    let backend = s.slicing.backend().await?;
    let tag = format!("settings-{}", new_id());
    let dir = s.slicing.work.join(&tag);
    std::fs::create_dir_all(&dir).map_err(io)?;
    let presets = match write_presets(s, &tag, &req, false).await {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let r = backend
        .export_settings(&dir, &presets.machine, &presets.process, &presets.filaments)
        .await;
    presets.remove();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(settings::values_list(&r?))
}

/// Orca's view of a model: size, and the flat faces it could lie on.
pub async fn inspect(s: &AppState, library_id: i64) -> Result<Value, AppError> {
    let backend = s.slicing.backend().await?;
    let dir = s.slicing.work.join(format!("inspect-{}", new_id()));
    std::fs::create_dir_all(&dir).map_err(io)?;
    let r = async {
        let entry = s.library.get(library_id).await?;
        let src = s.library.file_path(library_id).await?;
        let dest = dir.join(presets::safe_name(&entry.name));
        tokio::fs::copy(&src, &dest).await.map_err(io)?;
        backend.inspect_mesh(&dir, &dest).await
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// A swatch for one filament, centred on the printer's bed with its swatch process,
/// sliced and saved to "Sliced/Swatches" (Send-ready).
pub async fn swatch(s: &AppState, req: SwatchRequest) -> Result<SliceJobInfo, AppError> {
    let backend = s.slicing.backend().await?;
    // Which filament, for the text and the preset.
    let tag = format!("swatch-{}", new_id());
    let probe_req = SettingsRequest {
        printer_id: Some(req.printer_id),
        nozzle: req.nozzle,
        machine: None,
        process: None,
        filaments: vec![req.filament.clone()],
        overrides: Map::new(),
    };
    let probe = write_presets(s, &tag, &probe_req, true).await?;
    let dir = s.slicing.work.join(&tag);
    std::fs::create_dir_all(&dir).map_err(io)?;
    let bed = backend
        .export_settings(&dir, &probe.machine, &probe.process, &[])
        .await;
    let filament_id = probe.filament_ids.first().copied().flatten();
    probe.remove();
    let _ = std::fs::remove_dir_all(&dir);
    let bed = bed?;
    let (cx, cy) = bed
        .get("printable_area")
        .and_then(bed_centre)
        .ok_or_else(|| AppError::Internal("The machine preset has no bed size.".into()))?;

    // Text: the request's, else the filament's default lines.
    let (mut l1, mut l2) = (String::new(), String::new());
    if let (Some(fid), Some(sm)) = (filament_id, s.tracking.store()) {
        if let Some((row, _)) = exports::export_filaments(sm, Some(&[fid]))
            .await?
            .into_iter()
            .next()
        {
            (l1, l2) = exports::swatch_lines(&row);
        }
    }
    let lines = exports::SwatchLines {
        line1: req.line1.unwrap_or(l1),
        line2: req.line2.unwrap_or(l2),
    };
    let stl = exports::swatch_stl(lines.clone()).await?;
    let mut mesh = {
        let tmp = s.library.tmp_dir().join(format!("{tag}.stl"));
        std::fs::write(&tmp, &stl).map_err(io)?;
        let m = Mesh::read(&tmp);
        let _ = std::fs::remove_file(&tmp);
        m?
    };
    mesh.centre_on(cx, cy);
    let name = exports::swatch_file_name(filament_id, &lines);
    // The centred STL goes into the Library's temp folder; the job copies it.
    let staged = s.library.tmp_dir().join(&name);
    mesh.write(&staged)?;
    let entry = s.library.add_file("Swatches/STL", &name, &staged).await;
    let entry = match entry {
        Ok(e) => e,
        Err(e) => {
            let _ = std::fs::remove_file(&staged);
            return Err(e);
        }
    };
    let job = start_inner(
        s,
        SliceRequest {
            printer_id: Some(req.printer_id),
            nozzle: req.nozzle,
            machine: None,
            process: None,
            parts: vec![SlicePart {
                library_id: entry.id,
                copies: 1,
                filament: 1,
                ground: None,
                model_only: false,
                plate: None,
            }],
            filaments: vec![req.filament],
            arrange: false,
            orient: false,
            overrides: Map::new(),
            name: Some(stem(&name)),
            plate: None,
        },
        Some((SWATCH_FOLDER.to_owned(), None)),
    )
    .await?;
    if !req.wait {
        return Ok(job);
    }
    let mut rx = s.bus_tx.subscribe();
    loop {
        let cur = s.slicing.job(&job.id).await?;
        if cur.state.finished() && (cur.state != SliceState::Done || cur.error.is_some()) {
            return Ok(cur);
        }
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Err(broadcast::error::RecvError::Closed)) => return Ok(cur),
            _ => continue,
        }
    }
}

impl Slicing {
    /// Drop finished jobs older than [`KEEP_FINISHED`] and their files.
    pub async fn sweep(&self) -> usize {
        let now = chrono::Utc::now();
        let gone: Vec<Job> = {
            let mut jobs = self.jobs.lock().await;
            let ids: Vec<String> = jobs
                .values()
                .filter(|j| j.expired(now))
                .map(|j| j.info.id.clone())
                .collect();
            ids.iter().filter_map(|id| jobs.remove(id)).collect()
        };
        for j in &gone {
            let _ = std::fs::remove_dir_all(&j.dir);
        }
        gone.len()
    }
}

/// Startup: search for Orca in the background; expire old results hourly.
pub fn spawn_scan(s: &AppState) {
    let state = s.clone();
    tokio::spawn(async move {
        state.slicing.rescan(&state.foreman_db.pool).await;
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            let n = state.slicing.sweep().await;
            if n > 0 {
                info!(jobs = n, "slicer: expired old slice results");
            }
        }
    });
}
