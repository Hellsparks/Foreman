//! Repository functions for `slicer_printer` (which Orca presets a printer slices
//! with, per nozzle size), `slicer_last_nozzle` and `slice_output` (what a saved
//! sliced file was made from).

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::error::AppError;

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// Nozzle sizes are kept to 0.01 mm.
pub fn round_nozzle(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

/// A printer's slicing setup for one nozzle size.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterMapping {
    /// Orca machine preset ("Bambu Lab A1 0.4 nozzle").
    pub machine_preset: String,
    /// Nozzle size in mm; when left out, read from the machine preset's name.
    pub nozzle: Option<f64>,
    /// Process used when a slice names none.
    pub default_process: Option<String>,
    /// Processes offered for this printer; empty = every one that fits the machine.
    #[serde(default)]
    pub allowed_processes: Vec<String>,
    /// Process for swatches (the direct path); falls back to the default process.
    pub swatch_process: Option<String>,
}

#[derive(FromRow)]
struct Row {
    printer_id: i64,
    nozzle: f64,
    machine_preset: String,
    default_process: Option<String>,
    allowed_processes_json: String,
    swatch_process: Option<String>,
}

impl Row {
    fn split(self) -> (i64, PrinterMapping) {
        (
            self.printer_id,
            PrinterMapping {
                machine_preset: self.machine_preset,
                nozzle: Some(self.nozzle),
                default_process: self.default_process,
                allowed_processes: serde_json::from_str(&self.allowed_processes_json)
                    .unwrap_or_default(),
                swatch_process: self.swatch_process,
            },
        )
    }
}

macro_rules! select {
    ($rest:literal) => {
        concat!(
            "SELECT printer_id, nozzle, machine_preset, default_process, ",
            "allowed_processes_json, swatch_process FROM slicer_printer ",
            $rest
        )
    };
}

/// The mapping for one printer and nozzle size.
pub async fn get(
    pool: &SqlitePool,
    printer_id: i64,
    nozzle: f64,
) -> Result<Option<PrinterMapping>, AppError> {
    let row: Option<Row> =
        sqlx::query_as(select!("WHERE printer_id = ? AND ABS(nozzle - ?) < 0.001"))
            .bind(printer_id)
            .bind(round_nozzle(nozzle))
            .fetch_optional(pool)
            .await
            .map_err(db)?;
    Ok(row.map(|r| r.split().1))
}

/// Every nozzle size set up for one printer, smallest first.
pub async fn for_printer(
    pool: &SqlitePool,
    printer_id: i64,
) -> Result<Vec<PrinterMapping>, AppError> {
    let rows: Vec<Row> = sqlx::query_as(select!("WHERE printer_id = ? ORDER BY nozzle"))
        .bind(printer_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;
    Ok(rows.into_iter().map(|r| r.split().1).collect())
}

/// Every printer's mappings: (printer id, mapping), by printer then nozzle.
pub async fn list(pool: &SqlitePool) -> Result<Vec<(i64, PrinterMapping)>, AppError> {
    let rows: Vec<Row> = sqlx::query_as(select!("ORDER BY printer_id, nozzle"))
        .fetch_all(pool)
        .await
        .map_err(db)?;
    Ok(rows.into_iter().map(Row::split).collect())
}

/// Store one nozzle's mapping; `m.nozzle` must be set.
pub async fn put(pool: &SqlitePool, printer_id: i64, m: &PrinterMapping) -> Result<(), AppError> {
    let nozzle = m
        .nozzle
        .map(round_nozzle)
        .filter(|n| *n > 0.0)
        .ok_or_else(|| AppError::InvalidInput("Say which nozzle size this is for.".into()))?;
    let allowed = serde_json::to_string(&m.allowed_processes)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    sqlx::query(
        "INSERT INTO slicer_printer \
           (printer_id, nozzle, machine_preset, default_process, allowed_processes_json, swatch_process, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(printer_id, nozzle) DO UPDATE SET machine_preset = excluded.machine_preset, \
           default_process = excluded.default_process, \
           allowed_processes_json = excluded.allowed_processes_json, \
           swatch_process = excluded.swatch_process, updated_at = excluded.updated_at",
    )
    .bind(printer_id)
    .bind(nozzle)
    .bind(&m.machine_preset)
    .bind(&m.default_process)
    .bind(allowed)
    .bind(&m.swatch_process)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// Remove one nozzle's mapping, or all of a printer's (`nozzle` None).
pub async fn delete(
    pool: &SqlitePool,
    printer_id: i64,
    nozzle: Option<f64>,
) -> Result<(), AppError> {
    match nozzle {
        Some(n) => sqlx::query(
            "DELETE FROM slicer_printer WHERE printer_id = ? AND ABS(nozzle - ?) < 0.001",
        )
        .bind(printer_id)
        .bind(round_nozzle(n)),
        None => sqlx::query("DELETE FROM slicer_printer WHERE printer_id = ?").bind(printer_id),
    }
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// The nozzle a printer was last sliced for.
pub async fn last_nozzle(pool: &SqlitePool, printer_id: i64) -> Result<Option<f64>, AppError> {
    sqlx::query_scalar("SELECT nozzle FROM slicer_last_nozzle WHERE printer_id = ?")
        .bind(printer_id)
        .fetch_optional(pool)
        .await
        .map_err(db)
}

pub async fn set_last_nozzle(
    pool: &SqlitePool,
    printer_id: i64,
    nozzle: f64,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO slicer_last_nozzle (printer_id, nozzle, updated_at) VALUES (?, ?, ?) \
         ON CONFLICT(printer_id) DO UPDATE SET nozzle = excluded.nozzle, updated_at = excluded.updated_at",
    )
    .bind(printer_id)
    .bind(round_nozzle(nozzle))
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// Record what a saved sliced file (a Library entry) was made from.
pub async fn record_output(
    pool: &SqlitePool,
    entry_id: i64,
    printer_id: Option<i64>,
    sources: &serde_json::Value,
    settings: &serde_json::Value,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT OR REPLACE INTO slice_output (entry_id, printer_id, sources_json, settings_json, created_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(entry_id)
    .bind(printer_id)
    .bind(sources.to_string())
    .bind(settings.to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// What a saved sliced file was made from: (printer, sources, settings).
pub async fn output(
    pool: &SqlitePool,
    entry_id: i64,
) -> Result<Option<(Option<i64>, serde_json::Value, serde_json::Value)>, AppError> {
    let row: Option<(Option<i64>, String, String)> = sqlx::query_as(
        "SELECT printer_id, sources_json, settings_json FROM slice_output WHERE entry_id = ?",
    )
    .bind(entry_id)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    Ok(row.map(|(p, s, t)| {
        (
            p,
            serde_json::from_str(&s).unwrap_or_default(),
            serde_json::from_str(&t).unwrap_or_default(),
        )
    }))
}
