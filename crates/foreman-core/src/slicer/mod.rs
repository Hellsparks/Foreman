//! Slicing with the OrcaSlicer command line (docs/slicer.md, docs/orca-probe.md).
//!
//! - [`discover`]: find an Orca however it is installed and probe it ([`Launcher`]).
//! - [`datadir`]: Foreman's private Orca data folder (system bundles, overlays).
//! - [`presets`]: overlay presets, the preset list, imports, printer suggestions.
//! - [`run`]: one Orca process (timeout, cancel, progress pipe) and the
//!   [`LocalCli`] backend.
//! - [`output`]: `result.json`, `plate_N.statistics.json`, warnings.
//! - [`mesh`]: STL rotate/centre for ground faces and swatches.
//! - [`settings`]: `--export-settings` and the bundled settings schema.

pub mod datadir;
pub mod discover;
pub mod job;
pub mod merge;
pub mod mesh;
pub mod output;
pub mod presets;
pub mod run;
pub mod settings;
pub mod version;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::error::AppError;

pub use discover::{LaunchKind, Launcher, OrcaStatus};
pub use run::LocalCli;
pub use version::Version;

/// The oldest Orca whose CLI does what Foreman needs (`--ground-face-point`,
/// `--export-statistics`, `--inspect-mesh`, inheritance on `--load-settings`).
pub const MIN_VERSION: Version = Version(2, 5, 0);

/// Every flag Foreman passes; a build without one of them is refused.
pub const REQUIRED_FLAGS: &[&str] = &[
    "--datadir",
    "--load-settings",
    "--load-filaments",
    "--load-filament-ids",
    "--clone-objects",
    "--arrange",
    "--orient",
    "--slice",
    "--outputdir",
    "--export-3mf",
    "--export-statistics",
    "--export-settings",
    "--inspect-mesh",
    "--ground-face-point",
    "--mstpp",
    "--pipe",
];

/// Progress of one slice, from Orca's `--pipe` messages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SliceProgress {
    /// Orca's own words ("Generating walls").
    pub message: String,
    /// 0–100 over the whole run.
    pub percent: u32,
    /// Plate being sliced (1-based; 0 before slicing starts).
    pub plate: u32,
    pub plate_count: u32,
}

/// How to lay a part on the bed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Ground {
    /// The convex hull face containing this point (object coordinates, as
    /// `--inspect-mesh` reports face centres).
    Point { point: [f64; 3] },
    /// The hull face whose outward normal is closest to this direction.
    Normal { normal: [f64; 3] },
    /// The largest hull face.
    Largest,
}

/// One Orca slice, as files on disk: what the backend runs.
#[derive(Debug, Clone)]
pub struct SliceSpec {
    /// Per-job folder: cwd, outputs, overlays. Created by the caller.
    pub job_dir: PathBuf,
    /// Model files (STL / 3MF), in object order.
    pub models: Vec<PathBuf>,
    /// Machine and process preset files (overlays in the datadir's user tree).
    pub machine: PathBuf,
    pub process: PathBuf,
    /// Filament preset files; object `i` prints with `filaments[filament_of[i]]`.
    pub filaments: Vec<PathBuf>,
    /// 1-based filament index per object (`--load-filament-ids`); empty = all 1.
    pub filament_of: Vec<u32>,
    /// Copies per object (`--clone-objects`); empty = one each.
    pub copies: Vec<u32>,
    pub arrange: bool,
    pub orient: bool,
    /// `--align-to-y-axis` for Arrange; None = Orca's default (on for i3 beds).
    pub align_to_y: Option<bool>,
    pub ground: Option<Ground>,
    /// Name of the exported `.gcode.3mf` (inside `job_dir/out`).
    pub output_name: String,
    /// The plate to slice (`--slice N`, 1-based); 0 = every plate.
    pub plate: u32,
    /// Wall-clock limit for the whole run.
    pub timeout: std::time::Duration,
}

/// What a finished slice left behind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceOutcome {
    pub result: output::SliceResult,
    pub plates: Vec<output::PlateStats>,
    /// The `.gcode.3mf` (thumbnails, statistics and every plate's G-code inside).
    pub three_mf: PathBuf,
    /// `plate_N.gcode`, in plate order.
    pub gcode: Vec<PathBuf>,
}

/// A slicer Foreman can drive. Only [`LocalCli`] exists today; a remote worker
/// (another machine running Orca) implements the same calls later.
#[async_trait]
pub trait SlicerBackend: Send + Sync {
    /// What was found and why (version, how it was found, or why not).
    fn info(&self) -> OrcaStatus;

    /// Slice; `progress` gets every `--pipe` message. Cancelled → `AppError::InvalidInput("cancelled")`.
    async fn slice(
        &self,
        spec: &SliceSpec,
        progress: &(dyn Fn(SliceProgress) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<SliceOutcome, AppError>;

    /// The fully merged settings (machine + process + filaments) as Orca exports them.
    async fn export_settings(
        &self,
        job_dir: &std::path::Path,
        machine: &std::path::Path,
        process: &std::path::Path,
        filaments: &[PathBuf],
    ) -> Result<serde_json::Map<String, serde_json::Value>, AppError>;

    /// `--inspect-mesh` for one model: bounding boxes and the faces it can lie on.
    async fn inspect_mesh(
        &self,
        job_dir: &std::path::Path,
        model: &std::path::Path,
    ) -> Result<serde_json::Value, AppError>;

    /// Every system preset the installed Orca ships (one `--debug 5` run).
    async fn system_presets(
        &self,
        job_dir: &std::path::Path,
    ) -> Result<Vec<presets::PresetEntry>, AppError>;
}
