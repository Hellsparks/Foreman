//! Repository for `shaketune_run`, `shaketune_tag` and `shaketune_run_tag` (doc 15).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::{
    error::AppError,
    shaketune::{Console, Curves, Kind, Metrics},
};

/// What was known about the printer and the test when the run was copied.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ShakeTuneParams")]
pub struct RunParams {
    /// The G-code command that started it, when still in the console history.
    pub command: Option<String>,
    pub kinematics: Option<String>,
    pub max_freq: f64,
    pub klipper_version: Option<String>,
    /// `[printer] square_corner_velocity` when the run was copied.
    #[serde(default)]
    pub scv: Option<f64>,
}

/// One run, as listed.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export, rename = "ShakeTuneRun")]
pub struct Run {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub printer_id: i64,
    pub kind: Kind,
    /// The result's file name without extension.
    pub stem: String,
    #[ts(type = "string")]
    pub ran_at: DateTime<Utc>,
    #[ts(type = "string")]
    pub imported_at: DateTime<Utc>,
    /// `watched` (copied as it appeared) or `imported` (already on the printer).
    pub source: String,
    pub params: RunParams,
    pub console: Console,
    pub metrics: Metrics,
    pub st_version: Option<String>,
    pub has_graph: bool,
    pub has_raw: bool,
    /// Curves were computed; kept even after the raw data is pruned.
    pub has_curves: bool,
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub note_by: Option<String>,
    #[ts(type = "string | null")]
    pub note_at: Option<DateTime<Utc>>,
    pub is_baseline: bool,
}

#[derive(FromRow)]
struct Row {
    id: i64,
    printer_id: i64,
    kind: String,
    stem: String,
    ran_at: String,
    imported_at: String,
    source: String,
    params_json: Option<String>,
    console_json: Option<String>,
    metrics_json: Option<String>,
    png_path: Option<String>,
    raw_path: Option<String>,
    has_curves: bool,
    st_version: Option<String>,
    note: Option<String>,
    note_by: Option<String>,
    note_at: Option<String>,
    is_baseline: bool,
}

const COLS: &str = "id, printer_id, kind, stem, ran_at, imported_at, source, params_json, \
     console_json, metrics_json, png_path, raw_path, st_version, note, note_by, note_at, \
     is_baseline, curves_json IS NOT NULL AS has_curves";

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn from_json<T: Default + for<'de> Deserialize<'de>>(s: Option<&str>) -> T {
    s.and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

fn to_json<T: Serialize>(v: &T) -> Result<String, AppError> {
    serde_json::to_string(v).map_err(|e| AppError::Database(e.to_string()))
}

impl Row {
    fn into_run(self, tags: Vec<String>) -> Result<Run, AppError> {
        let kind = Kind::parse(&self.kind)
            .ok_or_else(|| AppError::Database(format!("unknown run kind {}", self.kind)))?;
        Ok(Run {
            id: self.id,
            printer_id: self.printer_id,
            kind,
            stem: self.stem,
            ran_at: self.ran_at.parse().unwrap_or_else(|_| Utc::now()),
            imported_at: self.imported_at.parse().unwrap_or_else(|_| Utc::now()),
            source: self.source,
            params: from_json(self.params_json.as_deref()),
            console: from_json(self.console_json.as_deref()),
            metrics: from_json(self.metrics_json.as_deref()),
            st_version: self.st_version,
            has_graph: self.png_path.is_some(),
            has_raw: self.raw_path.is_some(),
            has_curves: self.has_curves,
            tags,
            note: self.note,
            note_by: self.note_by,
            note_at: self.note_at.and_then(|s| s.parse().ok()),
            is_baseline: self.is_baseline,
        })
    }
}

/// A run to insert.
pub struct NewRun<'a> {
    pub printer_id: i64,
    pub kind: Kind,
    pub stem: &'a str,
    pub ran_at: DateTime<Utc>,
    pub source: &'a str,
    pub params: &'a RunParams,
    pub console: &'a Console,
    pub png_path: &'a str,
    pub raw_path: Option<&'a str>,
    pub st_version: Option<&'a str>,
}

/// Inserts a run; None if it is already stored.
pub async fn insert(pool: &SqlitePool, run: &NewRun<'_>) -> Result<Option<i64>, AppError> {
    let res = sqlx::query(
        "INSERT OR IGNORE INTO shaketune_run (printer_id, kind, stem, ran_at, imported_at, \
         source, params_json, console_json, png_path, raw_path, st_version) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(run.printer_id)
    .bind(run.kind.as_str())
    .bind(run.stem)
    .bind(run.ran_at.to_rfc3339())
    .bind(Utc::now().to_rfc3339())
    .bind(run.source)
    .bind(to_json(run.params)?)
    .bind(to_json(run.console)?)
    .bind(run.png_path)
    .bind(run.raw_path)
    .bind(run.st_version)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

pub async fn exists(
    pool: &SqlitePool,
    printer_id: i64,
    kind: Kind,
    stem: &str,
) -> Result<bool, AppError> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM shaketune_run WHERE printer_id = ? AND kind = ? AND stem = ?",
    )
    .bind(printer_id)
    .bind(kind.as_str())
    .bind(stem)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    Ok(found.is_some())
}

/// Runs, newest first.
pub async fn list(
    pool: &SqlitePool,
    printer_id: Option<i64>,
    kind: Option<Kind>,
) -> Result<Vec<Run>, AppError> {
    let sql = format!(
        "SELECT {COLS} FROM shaketune_run \
         WHERE (?1 IS NULL OR printer_id = ?1) AND (?2 IS NULL OR kind = ?2) \
         ORDER BY ran_at DESC, id DESC"
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(printer_id)
        .bind(kind.map(Kind::as_str))
        .fetch_all(pool)
        .await
        .map_err(db)?;
    let tags: Vec<(i64, String)> = sqlx::query_as(
        "SELECT rt.run_id, t.name FROM shaketune_run_tag rt \
         JOIN shaketune_tag t ON t.id = rt.tag_id ORDER BY t.name",
    )
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|r| {
            let own = tags
                .iter()
                .filter(|(id, _)| *id == r.id)
                .map(|(_, name)| name.clone())
                .collect();
            r.into_run(own)
        })
        .collect()
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<Run, AppError> {
    let sql = format!("SELECT {COLS} FROM shaketune_run WHERE id = ?");
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?
        .ok_or_else(|| AppError::NotFound(format!("run {id}")))?;
    let tags = sqlx::query_scalar(
        "SELECT t.name FROM shaketune_run_tag rt JOIN shaketune_tag t ON t.id = rt.tag_id \
         WHERE rt.run_id = ? ORDER BY t.name",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    row.into_run(tags)
}

/// Stored paths of a run: (graph, raw data).
pub async fn paths(
    pool: &SqlitePool,
    id: i64,
) -> Result<(Option<String>, Option<String>), AppError> {
    sqlx::query_as("SELECT png_path, raw_path FROM shaketune_run WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?
        .ok_or_else(|| AppError::NotFound(format!("run {id}")))
}

pub async fn curves(pool: &SqlitePool, id: i64) -> Result<Option<Curves>, AppError> {
    let json: Option<String> =
        sqlx::query_scalar("SELECT curves_json FROM shaketune_run WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await
            .map_err(db)?
            .flatten();
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

pub async fn set_analysis(
    pool: &SqlitePool,
    id: i64,
    curves: &Curves,
    metrics: &Metrics,
) -> Result<(), AppError> {
    sqlx::query("UPDATE shaketune_run SET curves_json = ?, metrics_json = ? WHERE id = ?")
        .bind(to_json(curves)?)
        .bind(to_json(metrics)?)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// `note`: empty clears it (and who wrote it).
pub async fn set_note(pool: &SqlitePool, id: i64, note: &str, by: &str) -> Result<(), AppError> {
    let note = note.trim();
    let (note, by, at) = if note.is_empty() {
        (None, None, None)
    } else {
        (Some(note), Some(by), Some(Utc::now().to_rfc3339()))
    };
    sqlx::query("UPDATE shaketune_run SET note = ?, note_by = ?, note_at = ? WHERE id = ?")
        .bind(note)
        .bind(by)
        .bind(at)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// Makes the run its printer's baseline for its kind, or takes the flag away.
pub async fn set_baseline(pool: &SqlitePool, id: i64, baseline: bool) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db)?;
    if baseline {
        sqlx::query(
            "UPDATE shaketune_run SET is_baseline = 0 WHERE (printer_id, kind) = \
             (SELECT printer_id, kind FROM shaketune_run WHERE id = ?)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    sqlx::query("UPDATE shaketune_run SET is_baseline = ? WHERE id = ?")
        .bind(baseline)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)
}

/// Replaces a run's tags. Tags no run uses any more are removed.
pub async fn set_tags(pool: &SqlitePool, id: i64, tags: &[String]) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("DELETE FROM shaketune_run_tag WHERE run_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    for name in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        sqlx::query("INSERT OR IGNORE INTO shaketune_tag (name) VALUES (?)")
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query(
            "INSERT OR IGNORE INTO shaketune_run_tag (run_id, tag_id) \
             SELECT ?, id FROM shaketune_tag WHERE name = ?",
        )
        .bind(id)
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    sqlx::query("DELETE FROM shaketune_tag WHERE id NOT IN (SELECT tag_id FROM shaketune_run_tag)")
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)
}

pub async fn all_tags(pool: &SqlitePool) -> Result<Vec<String>, AppError> {
    sqlx::query_scalar("SELECT name FROM shaketune_tag ORDER BY name")
        .fetch_all(pool)
        .await
        .map_err(db)
}

/// Raw files beyond the newest `keep` runs that have one: (run id, path).
pub async fn raw_beyond(
    pool: &SqlitePool,
    printer_id: i64,
    keep: u32,
) -> Result<Vec<(i64, String)>, AppError> {
    sqlx::query_as(
        "SELECT id, raw_path FROM shaketune_run WHERE printer_id = ? AND raw_path IS NOT NULL \
         ORDER BY ran_at DESC, id DESC LIMIT -1 OFFSET ?",
    )
    .bind(printer_id)
    .bind(keep)
    .fetch_all(pool)
    .await
    .map_err(db)
}

pub async fn clear_raw(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    sqlx::query("UPDATE shaketune_run SET raw_path = NULL WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::ForemanDb::connect(&dir.path().join("s.db"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
             VALUES (1, 'p', 'moonraker', '[]', 'x', 'x')",
        )
        .execute(&db.pool)
        .await
        .unwrap();
        (dir, db.pool)
    }

    fn run<'a>(stem: &'a str, params: &'a RunParams, console: &'a Console) -> NewRun<'a> {
        NewRun {
            printer_id: 1,
            kind: Kind::Belts,
            stem,
            ran_at: Utc::now(),
            source: "watched",
            params,
            console,
            png_path: "a.png",
            raw_path: Some("a.stdata"),
            st_version: None,
        }
    }

    #[tokio::test]
    async fn one_row_per_result_and_one_baseline_per_kind() {
        let (_dir, pool) = pool().await;
        let (params, console) = (RunParams::default(), Console::default());
        let a = insert(&pool, &run("a", &params, &console))
            .await
            .unwrap()
            .unwrap();
        let b = insert(&pool, &run("b", &params, &console))
            .await
            .unwrap()
            .unwrap();
        assert!(insert(&pool, &run("a", &params, &console))
            .await
            .unwrap()
            .is_none());

        set_baseline(&pool, a, true).await.unwrap();
        set_baseline(&pool, b, true).await.unwrap();
        assert!(!get(&pool, a).await.unwrap().is_baseline);
        assert!(get(&pool, b).await.unwrap().is_baseline);

        set_tags(
            &pool,
            a,
            &["New belts".into(), " new belts ".into(), "".into()],
        )
        .await
        .unwrap();
        assert_eq!(get(&pool, a).await.unwrap().tags, vec!["New belts"]);
        set_tags(&pool, a, &[]).await.unwrap();
        assert!(all_tags(&pool).await.unwrap().is_empty());

        set_note(&pool, a, " tightened ", "me").await.unwrap();
        let got = get(&pool, a).await.unwrap();
        assert_eq!(got.note.as_deref(), Some("tightened"));
        assert_eq!(got.note_by.as_deref(), Some("me"));

        assert_eq!(raw_beyond(&pool, 1, 1).await.unwrap().len(), 1);
    }
}
