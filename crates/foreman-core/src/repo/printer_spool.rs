//! Spools assigned in Foreman per printer tool (`printer_spool`, doc 11
//! `filament.identity = "assigned"`): for printers that can't report what's loaded
//! and have no host plugin holding the selection.

use chrono::Utc;
use sqlx::SqlitePool;

use crate::error::AppError;

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// `(tool, spool_id)` pairs for one printer, by tool.
pub async fn list(pool: &SqlitePool, printer_id: i64) -> Result<Vec<(u32, i64)>, AppError> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT tool, spool_id FROM printer_spool WHERE printer_id = ? ORDER BY tool",
    )
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .filter_map(|(t, s)| u32::try_from(t).ok().map(|t| (t, s)))
        .collect())
}

/// Assign (or clear with `None`) the spool in `tool`.
pub async fn set(
    pool: &SqlitePool,
    printer_id: i64,
    tool: u32,
    spool_id: Option<i64>,
) -> Result<(), AppError> {
    match spool_id {
        Some(id) => sqlx::query(
            "INSERT INTO printer_spool (printer_id, tool, spool_id, assigned_at) \
             VALUES (?, ?, ?, ?) \
             ON CONFLICT (printer_id, tool) DO UPDATE SET spool_id = excluded.spool_id, \
             assigned_at = excluded.assigned_at",
        )
        .bind(printer_id)
        .bind(tool)
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await
        .map_err(db)?,
        None => sqlx::query("DELETE FROM printer_spool WHERE printer_id = ? AND tool = ?")
            .bind(printer_id)
            .bind(tool)
            .execute(pool)
            .await
            .map_err(db)?,
    };
    Ok(())
}

/// The `(printer_id, tool)` pairs a spool is assigned to.
pub async fn holding(pool: &SqlitePool, spool_id: i64) -> Result<Vec<(i64, u32)>, AppError> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT printer_id, tool FROM printer_spool WHERE spool_id = ? ORDER BY printer_id, tool",
    )
    .bind(spool_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .filter_map(|(p, t)| u32::try_from(t).ok().map(|t| (p, t)))
        .collect())
}

/// Every spool assigned somewhere, with where: `(printer_id, tool, spool_id)`.
pub async fn all(pool: &SqlitePool) -> Result<Vec<(i64, u32, i64)>, AppError> {
    let rows: Vec<(i64, i64, i64)> =
        sqlx::query_as("SELECT printer_id, tool, spool_id FROM printer_spool")
            .fetch_all(pool)
            .await
            .map_err(db)?;
    Ok(rows
        .into_iter()
        .filter_map(|(p, t, s)| u32::try_from(t).ok().map(|t| (p, t, s)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ForemanDb;

    #[tokio::test]
    async fn assign_replace_clear() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        let pool = &db.pool;
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, sort_order, created_at, updated_at) \
             VALUES (1, 'P', 'octoprint', '[]', 0, 'x', 'x')",
        )
        .execute(pool)
        .await
        .expect("printer");
        set(pool, 1, 0, Some(5)).await.expect("set");
        set(pool, 1, 1, Some(6)).await.expect("set");
        set(pool, 1, 0, Some(7)).await.expect("replace");
        assert_eq!(list(pool, 1).await.expect("list"), [(0, 7), (1, 6)]);
        set(pool, 1, 1, None).await.expect("clear");
        assert_eq!(list(pool, 1).await.expect("list"), [(0, 7)]);
    }
}
