//! Repository functions for `slicer_printer` (which Orca presets a printer slices
//! with) and `slice_output` (what a saved sliced file was made from).

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::error::AppError;

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// A printer's slicing setup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterMapping {
    /// Orca machine preset ("Bambu Lab A1 0.4 nozzle").
    pub machine_preset: String,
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
    machine_preset: String,
    nozzle: Option<f64>,
    default_process: Option<String>,
    allowed_processes_json: String,
    swatch_process: Option<String>,
}

pub async fn get(pool: &SqlitePool, printer_id: i64) -> Result<Option<PrinterMapping>, AppError> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT machine_preset, nozzle, default_process, allowed_processes_json, swatch_process \
         FROM slicer_printer WHERE printer_id = ?",
    )
    .bind(printer_id)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    Ok(row.map(|r| PrinterMapping {
        machine_preset: r.machine_preset,
        nozzle: r.nozzle,
        default_process: r.default_process,
        allowed_processes: serde_json::from_str(&r.allowed_processes_json).unwrap_or_default(),
        swatch_process: r.swatch_process,
    }))
}

pub async fn put(pool: &SqlitePool, printer_id: i64, m: &PrinterMapping) -> Result<(), AppError> {
    let allowed = serde_json::to_string(&m.allowed_processes)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    sqlx::query(
        "INSERT INTO slicer_printer \
           (printer_id, machine_preset, nozzle, default_process, allowed_processes_json, swatch_process, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(printer_id) DO UPDATE SET machine_preset = excluded.machine_preset, \
           nozzle = excluded.nozzle, default_process = excluded.default_process, \
           allowed_processes_json = excluded.allowed_processes_json, \
           swatch_process = excluded.swatch_process, updated_at = excluded.updated_at",
    )
    .bind(printer_id)
    .bind(&m.machine_preset)
    .bind(m.nozzle)
    .bind(&m.default_process)
    .bind(allowed)
    .bind(&m.swatch_process)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

pub async fn delete(pool: &SqlitePool, printer_id: i64) -> Result<(), AppError> {
    sqlx::query("DELETE FROM slicer_printer WHERE printer_id = ?")
        .bind(printer_id)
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

/// Every printer's mapping: (printer id, mapping).
pub async fn list(pool: &SqlitePool) -> Result<Vec<(i64, PrinterMapping)>, AppError> {
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT printer_id FROM slicer_printer ORDER BY printer_id")
            .fetch_all(pool)
            .await
            .map_err(db)?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(m) = get(pool, id).await? {
            out.push((id, m));
        }
    }
    Ok(out)
}
