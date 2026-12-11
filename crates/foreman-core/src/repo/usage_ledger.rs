//! The filament usage ledger (doc 11, migration 0028): one row per deduction.
//!
//! A job tool has up to two rows: `live` (cumulative while it prints) and one closing row
//! (`reconcile`, `stop` or `measured`) holding the *correction* from the live total to the
//! final range, so the rows add up to the final range. A reweigh is a row too. The engine
//! writes rows with a unique `key`, which makes every deduction exactly-once: a restart or a
//! duplicate event finds the row already there.

use chrono::Utc;
use sqlx::SqlitePool;

use crate::{error::AppError, usage::Range};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerKind {
    Live,
    Reconcile,
    Stop,
    Measured,
    Reweigh,
}

impl LedgerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Reconcile => "reconcile",
            Self::Stop => "stop",
            Self::Measured => "measured",
            Self::Reweigh => "reweigh",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Live,
            Self::Reconcile,
            Self::Stop,
            Self::Measured,
            Self::Reweigh,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// `job:<id>:tool:<n>:<kind>`: the idempotency key of a job tool's row.
pub fn key(job_id: i64, tool: u32, kind: LedgerKind) -> String {
    format!("job:{job_id}:tool:{tool}:{}", kind.as_str())
}

#[derive(Debug, Clone, PartialEq)]
pub struct LedgerRow {
    pub id: i64,
    pub key: Option<String>,
    pub job_id: Option<i64>,
    pub tool: i64,
    pub spool_id: i64,
    pub kind: LedgerKind,
    pub range: Range,
    /// Grams of `range.best` already pushed into the spool's used weight.
    pub applied_best: f64,
    pub note: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Raw {
    id: i64,
    key: Option<String>,
    job_id: Option<i64>,
    tool: i64,
    spool_id: i64,
    kind: String,
    grams_best: f64,
    grams_min: f64,
    grams_max: f64,
    applied_best: f64,
    note: Option<String>,
}

impl Raw {
    fn into_row(self) -> Result<LedgerRow, AppError> {
        let kind = LedgerKind::parse(&self.kind).ok_or_else(|| {
            AppError::Database(format!("usage_ledger: unknown kind {}", self.kind))
        })?;
        Ok(LedgerRow {
            id: self.id,
            key: self.key,
            job_id: self.job_id,
            tool: self.tool,
            spool_id: self.spool_id,
            kind,
            range: Range {
                best: self.grams_best,
                min: self.grams_min,
                max: self.grams_max,
            },
            applied_best: self.applied_best,
            note: self.note,
        })
    }
}

const COLS: &str =
    "id, key, job_id, tool, spool_id, kind, grams_best, grams_min, grams_max, applied_best, note";

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn now() -> String {
    Utc::now().to_rfc3339()
}

async fn by_key(pool: &SqlitePool, key: &str) -> Result<Option<LedgerRow>, AppError> {
    sqlx::query_as::<_, Raw>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM usage_ledger WHERE key = ?"
    )))
    .bind(key)
    .fetch_optional(pool)
    .await
    .map_err(db)?
    .map(Raw::into_row)
    .transpose()
}

/// Write a row once. `None` when a row with this `key` already exists (a restart or a
/// duplicate event): nothing is changed, so nothing is counted twice.
#[allow(clippy::too_many_arguments)]
pub async fn insert_once(
    pool: &SqlitePool,
    key: &str,
    job_id: Option<i64>,
    tool: u32,
    spool_id: i64,
    kind: LedgerKind,
    range: Range,
    note: Option<&str>,
) -> Result<Option<LedgerRow>, AppError> {
    let t = now();
    let res = sqlx::query(
        "INSERT INTO usage_ledger (key, job_id, tool, spool_id, kind, grams_best, grams_min, grams_max, \
         applied_best, note, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?) \
         ON CONFLICT(key) DO NOTHING",
    )
    .bind(key)
    .bind(job_id)
    .bind(i64::from(tool))
    .bind(spool_id)
    .bind(kind.as_str())
    .bind(range.best)
    .bind(range.min)
    .bind(range.max)
    .bind(note)
    .bind(&t)
    .bind(&t)
    .execute(pool)
    .await
    .map_err(db)?;
    if res.rows_affected() == 0 {
        return Ok(None);
    }
    by_key(pool, key).await
}

/// A job tool's live row: created on the first step, then moved forward. It never moves
/// back (a late duplicate of an older progress event changes nothing). `applied_best` is
/// kept, so the engine pushes only the difference.
pub async fn upsert_live(
    pool: &SqlitePool,
    job_id: i64,
    tool: u32,
    spool_id: i64,
    range: Range,
) -> Result<LedgerRow, AppError> {
    let k = key(job_id, tool, LedgerKind::Live);
    let t = now();
    sqlx::query(
        "INSERT INTO usage_ledger (key, job_id, tool, spool_id, kind, grams_best, grams_min, grams_max, \
         applied_best, created_at, updated_at) VALUES (?, ?, ?, ?, 'live', ?, ?, ?, 0, ?, ?) \
         ON CONFLICT(key) DO UPDATE SET \
           grams_best = MAX(grams_best, excluded.grams_best), \
           grams_min = excluded.grams_min, grams_max = excluded.grams_max, updated_at = excluded.updated_at",
    )
    .bind(&k)
    .bind(job_id)
    .bind(i64::from(tool))
    .bind(spool_id)
    .bind(range.best)
    .bind(range.min)
    .bind(range.max)
    .bind(&t)
    .bind(&t)
    .execute(pool)
    .await
    .map_err(db)?;
    by_key(pool, &k)
        .await?
        .ok_or_else(|| AppError::Database("usage_ledger: live row vanished".into()))
}

/// A row without a key: a measured use reported by the host, a manual attribution, or a
/// reweigh. Each call is one row.
pub async fn add(
    pool: &SqlitePool,
    job_id: Option<i64>,
    tool: u32,
    spool_id: i64,
    kind: LedgerKind,
    range: Range,
    note: Option<&str>,
) -> Result<LedgerRow, AppError> {
    add_row(pool, job_id, tool, spool_id, kind, range, note, 0.0).await
}

/// Like [`add`], for a change Spoolman already holds (the host called `/use`, a weight
/// was typed in): the row starts fully applied, so it is never pushed a second time.
pub async fn add_applied(
    pool: &SqlitePool,
    job_id: Option<i64>,
    tool: u32,
    spool_id: i64,
    kind: LedgerKind,
    range: Range,
    note: Option<&str>,
) -> Result<LedgerRow, AppError> {
    add_row(pool, job_id, tool, spool_id, kind, range, note, range.best).await
}

#[allow(clippy::too_many_arguments)]
async fn add_row(
    pool: &SqlitePool,
    job_id: Option<i64>,
    tool: u32,
    spool_id: i64,
    kind: LedgerKind,
    range: Range,
    note: Option<&str>,
    applied_best: f64,
) -> Result<LedgerRow, AppError> {
    let t = now();
    let res = sqlx::query(
        "INSERT INTO usage_ledger (key, job_id, tool, spool_id, kind, grams_best, grams_min, grams_max, \
         applied_best, note, created_at, updated_at) VALUES (NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(job_id)
    .bind(i64::from(tool))
    .bind(spool_id)
    .bind(kind.as_str())
    .bind(range.best)
    .bind(range.min)
    .bind(range.max)
    .bind(applied_best)
    .bind(note)
    .bind(&t)
    .bind(&t)
    .execute(pool)
    .await
    .map_err(db)?;
    get(pool, res.last_insert_rowid()).await
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<LedgerRow, AppError> {
    sqlx::query_as::<_, Raw>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM usage_ledger WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db)?
    .ok_or_else(|| AppError::NotFound(format!("usage ledger row {id}")))?
    .into_row()
}

/// The live row of a job tool, if it has one.
pub async fn live_of(
    pool: &SqlitePool,
    job_id: i64,
    tool: u32,
) -> Result<Option<LedgerRow>, AppError> {
    by_key(pool, &key(job_id, tool, LedgerKind::Live)).await
}

/// Every row of a job.
pub async fn for_job(pool: &SqlitePool, job_id: i64) -> Result<Vec<LedgerRow>, AppError> {
    sqlx::query_as::<_, Raw>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM usage_ledger WHERE job_id = ? ORDER BY id"
    )))
    .bind(job_id)
    .fetch_all(pool)
    .await
    .map_err(db)?
    .into_iter()
    .map(Raw::into_row)
    .collect()
}

/// Rows whose best grams have not all been pushed into Spoolman yet (never applied, a
/// live row that moved, or a crash between the two).
pub async fn pending(pool: &SqlitePool) -> Result<Vec<LedgerRow>, AppError> {
    sqlx::query_as::<_, Raw>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM usage_ledger WHERE ABS(grams_best - applied_best) > 0.000001 ORDER BY id"
    )))
    .fetch_all(pool)
    .await
    .map_err(db)?
    .into_iter()
    .map(Raw::into_row)
    .collect()
}

/// Record that `applied` grams of the row are now inside Spoolman. Only ever called with
/// the best grams that were pushed, after the push succeeded.
pub async fn mark_applied(pool: &SqlitePool, id: i64, applied: f64) -> Result<(), AppError> {
    sqlx::query("UPDATE usage_ledger SET applied_best = ?, updated_at = ? WHERE id = ?")
        .bind(applied)
        .bind(now())
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// The used ranges of a spool since it was last reweighed (the range a reweigh resets).
pub async fn entries_since_reweigh(
    pool: &SqlitePool,
    spool_id: i64,
) -> Result<Vec<Range>, AppError> {
    let rows: Vec<(f64, f64, f64)> = sqlx::query_as(
        "SELECT grams_best, grams_min, grams_max FROM usage_ledger \
         WHERE spool_id = ? AND kind <> 'reweigh' \
           AND id > COALESCE((SELECT MAX(id) FROM usage_ledger WHERE spool_id = ? AND kind = 'reweigh'), 0) \
         ORDER BY id",
    )
    .bind(spool_id)
    .bind(spool_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(best, min, max)| Range { best, min, max })
        .collect())
}

/// Every spool that has ledger rows (to refresh their ranges).
pub async fn spools(pool: &SqlitePool) -> Result<Vec<i64>, AppError> {
    sqlx::query_scalar("SELECT DISTINCT spool_id FROM usage_ledger ORDER BY spool_id")
        .fetch_all(pool)
        .await
        .map_err(db)
}

/// All rows of a spool, newest first (the spool's usage history).
pub async fn for_spool(
    pool: &SqlitePool,
    spool_id: i64,
    limit: i64,
) -> Result<Vec<LedgerRow>, AppError> {
    sqlx::query_as::<_, Raw>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM usage_ledger WHERE spool_id = ? ORDER BY id DESC LIMIT ?"
    )))
    .bind(spool_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db)?
    .into_iter()
    .map(Raw::into_row)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::ForemanDb, usage};

    async fn pool() -> (tempfile::TempDir, SqlitePool) {
        let tmp = tempfile::TempDir::new().expect("tmp");
        let db = ForemanDb::connect(&tmp.path().join("l.db"))
            .await
            .expect("db");
        (tmp, db.pool)
    }

    fn r(best: f64, min: f64, max: f64) -> Range {
        Range { best, min, max }
    }

    #[tokio::test]
    async fn a_row_with_a_key_is_written_once() {
        let (_t, p) = pool().await;
        let k = key(1, 0, LedgerKind::Reconcile);
        let first = insert_once(
            &p,
            &k,
            Some(1),
            0,
            7,
            LedgerKind::Reconcile,
            r(9.63, 9.15, 10.11),
            None,
        )
        .await
        .expect("insert");
        assert!(first.is_some());
        // The same event again (a restart, a duplicate): nothing is written.
        let again = insert_once(
            &p,
            &k,
            Some(1),
            0,
            7,
            LedgerKind::Reconcile,
            r(50.0, 50.0, 50.0),
            None,
        )
        .await
        .expect("insert");
        assert!(again.is_none());
        let rows = for_job(&p, 1).await.expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].range,
            r(9.63, 9.15, 10.11),
            "the first write stands"
        );
    }

    #[tokio::test]
    async fn the_live_row_only_moves_forward_and_keeps_what_was_applied() {
        let (_t, p) = pool().await;
        let a = upsert_live(&p, 5, 0, 7, r(2.0, 0.0, 9.63))
            .await
            .expect("live");
        mark_applied(&p, a.id, 2.0).await.expect("applied");
        // A late duplicate of an older progress event does not move it back.
        let b = upsert_live(&p, 5, 0, 7, r(1.0, 0.0, 9.63))
            .await
            .expect("live");
        assert_eq!((b.id, b.range.best, b.applied_best), (a.id, 2.0, 2.0));
        let c = upsert_live(&p, 5, 0, 7, r(4.0, 0.0, 9.63))
            .await
            .expect("live");
        assert_eq!((c.id, c.range.best, c.applied_best), (a.id, 4.0, 2.0));
        // 2 g are still to push.
        let pend = pending(&p).await.expect("pending");
        assert_eq!(pend.len(), 1);
        assert_eq!(pend[0].range.best - pend[0].applied_best, 2.0);
        mark_applied(&p, c.id, 4.0).await.expect("applied");
        assert!(pending(&p).await.expect("pending").is_empty());
    }

    #[tokio::test]
    async fn the_ledger_gives_the_spool_its_range_and_a_reweigh_resets_it() {
        let (_t, p) = pool().await;
        let st = usage::UsageSettings::default();
        // Two jobs of 100 g that finished: live row then the closing correction.
        for job in [1, 2] {
            let live = upsert_live(
                &p,
                job,
                0,
                7,
                usage::used_range(100.0, usage::Basis::Printing { progress: 1.0 }, &st),
            )
            .await
            .expect("live");
            let fin = usage::used_range(100.0, usage::Basis::Finished, &st);
            let corr = r(
                fin.best - live.range.best,
                fin.min - live.range.min,
                fin.max - live.range.max,
            );
            insert_once(
                &p,
                &key(job, 0, LedgerKind::Reconcile),
                Some(job),
                0,
                7,
                LedgerKind::Reconcile,
                corr,
                None,
            )
            .await
            .expect("closing");
        }
        let e = entries_since_reweigh(&p, 7).await.expect("entries");
        // 800 g left of a 1000 g spool after two 100 g prints (200 g used): ±5 g each.
        let left = usage::remaining_range(800.0, &e);
        assert!(
            (left.min - 790.0).abs() < 1e-9 && (left.max - 810.0).abs() < 1e-9,
            "{left:?}"
        );
        // A reweigh: the range starts again, from nothing.
        add(
            &p,
            None,
            0,
            7,
            LedgerKind::Reweigh,
            Range::exact(-3.0),
            Some("reweighed"),
        )
        .await
        .expect("reweigh");
        let e = entries_since_reweigh(&p, 7).await.expect("entries");
        assert!(e.is_empty());
        assert_eq!(usage::remaining_range(803.0, &e).spread(), 0.0);
        // The next job's range counts again.
        upsert_live(
            &p,
            3,
            0,
            7,
            usage::used_range(100.0, usage::Basis::Printing { progress: 0.0 }, &st),
        )
        .await
        .expect("live");
        assert_eq!(
            entries_since_reweigh(&p, 7).await.expect("entries").len(),
            1
        );
    }

    #[tokio::test]
    async fn existing_deductions_are_migrated_once_and_counted_as_applied() {
        // A database from before the ledger: a finished job and a cancelled one that
        // deducted, one that skipped (host_live), one with no spool.
        let tmp = tempfile::TempDir::new().expect("tmp");
        let path = tmp.path().join("m.db");
        let db = ForemanDb::connect(&path).await.expect("db");
        let p = db.pool;
        sqlx::query("DELETE FROM usage_ledger")
            .execute(&p)
            .await
            .expect("clear");
        let job = |id: i64, end: &str, state: &str, tools: &str| {
            let tools = tools.to_owned();
            let (end, state) = (end.to_owned(), state.to_owned());
            let p = p.clone();
            async move {
                sqlx::query(
                    "INSERT INTO job (id, printer_name, file_name, started_at, ended_at, end_state, deduct_state, tools_json) \
                     VALUES (?, 'P', 'f.gcode', '2026-12-01T10:00:00Z', '2026-12-01T11:00:00Z', ?, ?, ?)",
                )
                .bind(id)
                .bind(end)
                .bind(state)
                .bind(tools)
                .execute(&p)
                .await
                .expect("job");
            }
        };
        job(1, "complete", "done", r#"[{"index":0,"spool_id":7,"grams_deducted":9.63},{"index":1,"spool_id":8,"grams_deducted":2.5}]"#).await;
        job(
            2,
            "cancelled",
            "done",
            r#"[{"index":0,"spool_id":7,"grams_deducted":1.64}]"#,
        )
        .await;
        job(
            3,
            "complete",
            "skipped",
            r#"[{"index":0,"spool_id":7,"grams_deducted":0}]"#,
        )
        .await;
        job(
            4,
            "complete",
            "done",
            r#"[{"index":0,"spool_id":null,"grams_deducted":5.0}]"#,
        )
        .await;
        // Re-run the migration's data step (as a second start of an older database would).
        let sql = include_str!("../../migrations/0028_usage_ledger.sql");
        for _ in 0..2 {
            sqlx::raw_sql(sql).execute(&p).await.expect("migrate");
        }
        let rows: Vec<(i64, i64, String, f64, f64, f64)> = sqlx::query_as(
            "SELECT job_id, spool_id, kind, grams_best, applied_best, grams_max - grams_min FROM usage_ledger ORDER BY id",
        )
        .fetch_all(&p)
        .await
        .expect("rows");
        assert_eq!(
            rows,
            vec![
                (1, 7, "reconcile".to_string(), 9.63, 9.63, 0.0),
                (1, 8, "reconcile".to_string(), 2.5, 2.5, 0.0),
                (2, 7, "stop".to_string(), 1.64, 1.64, 0.0),
            ],
            "each real deduction once, already applied, range 0; skipped and spool-less jobs not at all"
        );
        assert!(
            pending(&p).await.expect("pending").is_empty(),
            "nothing to push into Spoolman again"
        );
    }
}
