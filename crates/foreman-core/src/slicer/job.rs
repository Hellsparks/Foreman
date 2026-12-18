//! What clients see of a slice job (the API's job object and the `slice` event).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    output::{PlateStats, SliceWarning},
    SliceProgress,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SliceState {
    /// Waiting for the one slicer slot.
    Queued,
    Slicing,
    /// Sliced; the file waits for Save or Discard.
    Done,
    Failed,
    Cancelled,
    /// Saved to the Library (`saved_entry_id`).
    Saved,
    /// Discarded; its files are gone.
    Discarded,
}

impl SliceState {
    /// No more changes except Save/Discard.
    pub fn finished(self) -> bool {
        !matches!(self, Self::Queued | Self::Slicing)
    }
}

/// A plate OrcaSlicer would not slice, and why (its message).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RefusedPlate {
    pub index: u32,
    pub reason: String,
}

/// One slice job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SliceJobInfo {
    pub id: String,
    pub state: SliceState,
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// File name the result gets ("bracket.gcode.3mf").
    pub name: String,
    /// The swatch direct path made it.
    pub swatch: bool,
    pub progress: Option<SliceProgress>,
    /// Why it failed (Orca's message), when it did.
    pub error: Option<String>,
    pub plates: Vec<PlateStats>,
    /// Plates OrcaSlicer refused when every plate was sliced (the others are in `plates`).
    #[serde(default)]
    pub refused: Vec<RefusedPlate>,
    pub warnings: Vec<SliceWarning>,
    /// Machine / process / filament presets used.
    pub machine: String,
    pub process: String,
    pub filaments: Vec<String>,
    /// Nozzle size (mm) sliced for.
    #[serde(default)]
    pub nozzle: Option<f64>,
    /// A filament preset was guessed (no exact match for the spool).
    pub guessed: Vec<String>,
    #[ts(type = "number | null")]
    pub saved_entry_id: Option<i64>,
    /// Every saved Library file: one `.gcode.3mf`, or one G-code per plate in plate order.
    #[serde(default)]
    #[ts(type = "number[]")]
    pub saved_entry_ids: Vec<i64>,
    /// Saved as `3mf` or `gcode` (null until saved).
    #[serde(default)]
    pub saved_format: Option<String>,
    /// RFC 3339.
    pub created_at: String,
    pub finished_at: Option<String>,
}
