//! Repository functions for the `job` table (task 3.6).
//!
//! A job is opened when a print starts and closed once when it ends ([`close`] only
//! touches a `running` row). Filament deduction is claimed with [`claim_deduction`],
//! a conditional `none → pending` update, so it runs at most once per job even if
//! the server restarts mid-print or an end event repeats.

use chrono::Utc;
use sqlx::{FromRow, QueryBuilder, Sqlite, SqlitePool};

use crate::{
    domain::{
        FailCategory, FailDayStat, FailReasonStat, FailUsageStat, Job, JobEnd, JobOutcome,
        JobStats, JobTool, OutcomeConfirmed, PrinterStats, UsageStat,
    },
    error::AppError,
};

#[derive(FromRow)]
struct JobRow {
    id: i64,
    printer_id: Option<i64>,
    printer_name: String,
    file_id: Option<i64>,
    file_name: String,
    queue_item_id: Option<i64>,
    started_at: String,
    ended_at: Option<String>,
    duration_secs: Option<i64>,
    end_state: String,
    outcome: Option<String>,
    fail_reason: Option<String>,
    error: Option<String>,
    usage_reporter: String,
    grams_planned: Option<f64>,
    grams_used: Option<f64>,
    grams_deducted: f64,
    material: Option<String>,
    tools_json: String,
    thumb_url: Option<String>,
    swatch_filament_id: Option<i64>,
    usage_source: Option<String>,
    progress_confirmed: Option<f64>,
    outcome_confirmed: Option<String>,
    fail_category: Option<String>,
}

impl JobRow {
    fn into_domain(self) -> Job {
        Job {
            id: self.id,
            printer_id: self.printer_id,
            printer_name: self.printer_name,
            file_id: self.file_id,
            file_name: self.file_name,
            queue_item_id: self.queue_item_id,
            started_at: self.started_at,
            ended_at: self.ended_at,
            duration_secs: self.duration_secs,
            end: JobEnd::parse(&self.end_state),
            outcome: self.outcome.as_deref().and_then(JobOutcome::parse),
            fail_reason: self.fail_reason,
            fail_category: self.fail_category.as_deref().and_then(FailCategory::parse),
            error: self.error,
            usage_reporter: self.usage_reporter,
            grams_planned: self.grams_planned,
            grams_used: self.grams_used,
            grams_deducted: self.grams_deducted,
            material: self.material,
            tools: serde_json::from_str(&self.tools_json).unwrap_or_default(),
            thumb_url: self.thumb_url,
            swatch_filament_id: self.swatch_filament_id,
            usage_source: self.usage_source,
            progress_confirmed: self.progress_confirmed,
            outcome_confirmed: self
                .outcome_confirmed
                .as_deref()
                .and_then(OutcomeConfirmed::parse),
        }
    }
}

const COLS: &str = "id, printer_id, printer_name, file_id, file_name, queue_item_id, started_at, \
     ended_at, duration_secs, end_state, outcome, fail_reason, error, usage_reporter, \
     grams_planned, grams_used, grams_deducted, material, tools_json, thumb_url, \
     swatch_filament_id, usage_source, progress_confirmed, outcome_confirmed, fail_category";

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn tools_json(tools: &[JobTool]) -> String {
    serde_json::to_string(tools).unwrap_or_else(|_| "[]".to_owned())
}

/// What is known when a print starts.
#[derive(Debug, Clone, Default)]
pub struct NewJob {
    pub printer_id: i64,
    pub printer_name: String,
    pub file_id: Option<i64>,
    pub file_name: String,
    pub queue_item_id: Option<i64>,
    pub usage_reporter: String,
    pub tools: Vec<JobTool>,
    pub thumb_url: Option<String>,
    /// The filament this print is a swatch of.
    pub swatch_filament_id: Option<i64>,
    /// `filament.usage` at start (doc 11).
    pub usage_source: Option<String>,
}

/// Open a running job, or attach to the printer's existing one.
///
/// This is the one place that decides "this printer already has an open job": the
/// database allows a single running job per printer (`ux_job_open_printer`), so when
/// the start path and the status-observed path race, the second insert loses at the
/// database and attaches to the winner's row instead. Returns the job and whether
/// this call created it.
pub async fn open_exclusive(pool: &SqlitePool, j: &NewJob) -> Result<(Job, bool), AppError> {
    let planned: Option<f64> = {
        let g: Vec<f64> = j.tools.iter().filter_map(|t| t.grams_planned).collect();
        (!g.is_empty()).then(|| g.iter().sum())
    };
    let material = j.tools.first().and_then(|t| t.material.clone());
    let res = sqlx::query(
        "INSERT INTO job (printer_id, printer_name, file_id, file_name, queue_item_id, \
         started_at, usage_reporter, grams_planned, material, tools_json, thumb_url, \
         swatch_filament_id, usage_source) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(j.printer_id)
    .bind(&j.printer_name)
    .bind(j.file_id)
    .bind(&j.file_name)
    .bind(j.queue_item_id)
    .bind(Utc::now().to_rfc3339())
    .bind(&j.usage_reporter)
    .bind(planned)
    .bind(material)
    .bind(tools_json(&j.tools))
    .bind(&j.thumb_url)
    .bind(j.swatch_filament_id)
    .bind(&j.usage_source)
    .execute(pool)
    .await;
    match res {
        Ok(r) => Ok((get(pool, r.last_insert_rowid()).await?, true)),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            let existing = running_for_printer(pool, j.printer_id)
                .await?
                .ok_or_else(|| AppError::Database("open job vanished during attach".into()))?;
            Ok((attach(pool, existing, j).await?, false))
        }
        Err(e) => Err(db(e)),
    }
}

/// Open a running job (or attach to the printer's open one); see [`open_exclusive`].
pub async fn open(pool: &SqlitePool, j: &NewJob) -> Result<Job, AppError> {
    Ok(open_exclusive(pool, j).await?.0)
}

/// Fill in what the second arrival knows and the first did not: a job the status
/// path opened from the printer's file name gets the Library file, plan and queue
/// item the start path has (and the other way round). Nothing already known is
/// overwritten.
pub async fn attach(pool: &SqlitePool, existing: Job, j: &NewJob) -> Result<Job, AppError> {
    let mut changed = false;
    if existing.file_id.is_none() && j.file_id.is_some() {
        let planned: Option<f64> = {
            let g: Vec<f64> = j.tools.iter().filter_map(|t| t.grams_planned).collect();
            (!g.is_empty()).then(|| g.iter().sum())
        };
        let material = j.tools.first().and_then(|t| t.material.clone());
        let n = sqlx::query(
            "UPDATE job SET file_id = ?, file_name = ?, usage_reporter = ?, grams_planned = ?, \
             material = ?, tools_json = ?, thumb_url = COALESCE(thumb_url, ?) \
             WHERE id = ? AND file_id IS NULL AND end_state = 'running'",
        )
        .bind(j.file_id)
        .bind(&j.file_name)
        .bind(&j.usage_reporter)
        .bind(planned)
        .bind(material)
        .bind(tools_json(&j.tools))
        .bind(&j.thumb_url)
        .bind(existing.id)
        .execute(pool)
        .await
        .map_err(db)?
        .rows_affected();
        changed |= n == 1;
    }
    if existing.queue_item_id.is_none() && j.queue_item_id.is_some() {
        let n = sqlx::query(
            "UPDATE job SET queue_item_id = ? \
             WHERE id = ? AND queue_item_id IS NULL AND end_state = 'running'",
        )
        .bind(j.queue_item_id)
        .bind(existing.id)
        .execute(pool)
        .await
        .map_err(db)?
        .rows_affected();
        changed |= n == 1;
    }
    if existing.swatch_filament_id.is_none() && j.swatch_filament_id.is_some() {
        let n = sqlx::query(
            "UPDATE job SET swatch_filament_id = ? \
             WHERE id = ? AND swatch_filament_id IS NULL AND end_state = 'running'",
        )
        .bind(j.swatch_filament_id)
        .bind(existing.id)
        .execute(pool)
        .await
        .map_err(db)?
        .rows_affected();
        changed |= n == 1;
    }
    if changed {
        get(pool, existing.id).await
    } else {
        Ok(existing)
    }
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<Job, AppError> {
    let sql = format!("SELECT {COLS} FROM job WHERE id = ?");
    let row: Option<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    row.map(JobRow::into_domain)
        .ok_or_else(|| AppError::NotFound(format!("job {id}")))
}

/// The printer's running job, if any (newest first).
pub async fn running_for_printer(
    pool: &SqlitePool,
    printer_id: i64,
) -> Result<Option<Job>, AppError> {
    let sql = format!(
        "SELECT {COLS} FROM job WHERE printer_id = ? AND end_state = 'running' \
         ORDER BY id DESC LIMIT 1"
    );
    let row: Option<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(printer_id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    Ok(row.map(JobRow::into_domain))
}

/// How a job ended.
#[derive(Debug, Clone)]
pub struct JobClose {
    pub end: JobEnd,
    pub duration_secs: Option<i64>,
    pub error: Option<String>,
    /// Starting outcome: cancelled → Cancelled, error → Failed, complete → None.
    pub outcome: Option<JobOutcome>,
    /// Per-tool `grams_used` filled in.
    pub tools: Vec<JobTool>,
    /// The last progress (0–1) the printer confirmed.
    pub progress_confirmed: Option<f64>,
    /// Whether the printer confirmed how it ended.
    pub outcome_confirmed: Option<OutcomeConfirmed>,
}

/// Close a running job. Returns false when it was already closed.
pub async fn close(pool: &SqlitePool, id: i64, c: &JobClose) -> Result<bool, AppError> {
    let used: Option<f64> = {
        let g: Vec<f64> = c.tools.iter().filter_map(|t| t.grams_used).collect();
        (!g.is_empty()).then(|| g.iter().sum())
    };
    let n = sqlx::query(
        "UPDATE job SET end_state = ?, ended_at = ?, duration_secs = ?, error = ?, \
         outcome = COALESCE(outcome, ?), grams_used = ?, tools_json = ?, \
         progress_confirmed = COALESCE(?, progress_confirmed), outcome_confirmed = ? \
         WHERE id = ? AND end_state = 'running'",
    )
    .bind(c.end.as_str())
    .bind(Utc::now().to_rfc3339())
    .bind(c.duration_secs)
    .bind(&c.error)
    .bind(c.outcome.map(JobOutcome::as_str))
    .bind(used)
    .bind(tools_json(&c.tools))
    .bind(c.progress_confirmed)
    .bind(c.outcome_confirmed.map(OutcomeConfirmed::as_str))
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?
    .rows_affected();
    Ok(n == 1)
}

/// Record the progress the printer confirmed for its running job (never lowered).
pub async fn record_progress(
    pool: &SqlitePool,
    printer_id: i64,
    progress: f64,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE job SET progress_confirmed = ? WHERE printer_id = ? AND end_state = 'running' \
         AND (progress_confirmed IS NULL OR progress_confirmed < ?)",
    )
    .bind(progress)
    .bind(printer_id)
    .bind(progress)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// Store the host's per-tool estimate (mm) on the printer's running job's tools,
/// adding tools the file plan didn't list. Returns whether anything changed.
pub async fn record_tool_estimates(
    pool: &SqlitePool,
    printer_id: i64,
    mm: &[f64],
) -> Result<bool, AppError> {
    let Some(job) = running_for_printer(pool, printer_id).await? else {
        return Ok(false);
    };
    let mut tools = job.tools.clone();
    for (i, &v) in mm.iter().enumerate() {
        let index = i as u32;
        match tools.iter_mut().find(|t| t.index == index) {
            Some(t) => t.mm_estimate = Some(v),
            None if v > 0.0 => tools.push(JobTool {
                index,
                mm_estimate: Some(v),
                ..Default::default()
            }),
            None => {}
        }
    }
    if tools == job.tools {
        return Ok(false);
    }
    sqlx::query("UPDATE job SET tools_json = ? WHERE id = ? AND end_state = 'running'")
        .bind(tools_json(&tools))
        .bind(job.id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(true)
}

/// Claim the job's deduction (`none → pending`). Only the caller that gets `true`
/// may deduct.
pub async fn claim_deduction(pool: &SqlitePool, id: i64) -> Result<bool, AppError> {
    let n = sqlx::query(
        "UPDATE job SET deduct_state = 'pending' WHERE id = ? AND deduct_state = 'none'",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?
    .rows_affected();
    Ok(n == 1)
}

/// Record what was deducted (`state` = done | skipped).
pub async fn finish_deduction(
    pool: &SqlitePool,
    id: i64,
    tools: &[JobTool],
    state: &str,
) -> Result<(), AppError> {
    let total: f64 = tools.iter().map(|t| t.grams_deducted).sum();
    sqlx::query("UPDATE job SET deduct_state = ?, grams_deducted = ?, tools_json = ? WHERE id = ?")
        .bind(state)
        .bind(total)
        .bind(tools_json(tools))
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

pub async fn deduct_state(pool: &SqlitePool, id: i64) -> Result<String, AppError> {
    sqlx::query_scalar("SELECT deduct_state FROM job WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?
        .ok_or_else(|| AppError::NotFound(format!("job {id}")))
}

pub async fn set_outcome(
    pool: &SqlitePool,
    id: i64,
    outcome: JobOutcome,
    fail_reason: Option<&str>,
    fail_category: Option<FailCategory>,
) -> Result<Job, AppError> {
    let mut reason = None;
    let mut category = None;
    if outcome == JobOutcome::Failed {
        reason = fail_reason.map(str::trim).filter(|r| !r.is_empty());
        category = fail_category.or_else(|| reason.and_then(FailCategory::classify));
        // A picked category replaces an old button's text; a real note stays.
        if fail_category.is_some() {
            reason = reason.filter(|r| !FailCategory::is_bare_name(r));
        }
    }
    let n =
        sqlx::query("UPDATE job SET outcome = ?, fail_reason = ?, fail_category = ? WHERE id = ?")
            .bind(outcome.as_str())
            .bind(reason)
            .bind(category.map(FailCategory::as_str))
            .bind(id)
            .execute(pool)
            .await
            .map_err(db)?
            .rows_affected();
    if n == 0 {
        return Err(AppError::NotFound(format!("job {id}")));
    }
    get(pool, id).await
}

/// Correct how long an ended job ran; `None` = unknown (it then counts no hours).
pub async fn set_duration(
    pool: &SqlitePool,
    id: i64,
    duration_secs: Option<i64>,
) -> Result<Job, AppError> {
    let job = get(pool, id).await?;
    if job.end == JobEnd::Running {
        return Err(AppError::InvalidInput(
            "job is still running; correct it after it ends".into(),
        ));
    }
    if duration_secs.is_some_and(|s| s < 0) {
        return Err(AppError::InvalidInput("duration must be 0 or more".into()));
    }
    sqlx::query("UPDATE job SET duration_secs = ? WHERE id = ?")
        .bind(duration_secs)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    get(pool, id).await
}

pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let n = sqlx::query("DELETE FROM job WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        return Err(AppError::NotFound(format!("job {id}")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

/// History filters. Dates are RFC 3339 or `YYYY-MM-DD`, compared to `started_at`.
#[derive(Debug, Clone, Default)]
pub struct JobFilter {
    pub printer_id: Option<i64>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Matches any tool's material, case-insensitive.
    pub material: Option<String>,
    pub spool_id: Option<i64>,
    /// good | failed | cancelled | unrated | running.
    pub outcome: Option<String>,
    /// Substring of the file name.
    pub q: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

fn push_filters(b: &mut QueryBuilder<Sqlite>, f: &JobFilter) {
    b.push(" WHERE 1=1");
    if let Some(p) = f.printer_id {
        b.push(" AND printer_id = ").push_bind(p);
    }
    if let Some(from) = &f.from {
        b.push(" AND started_at >= ").push_bind(from.clone());
    }
    if let Some(to) = &f.to {
        // A bare date means "through the end of that day".
        let to = if to.len() == 10 {
            format!("{to}T23:59:59.999999999+00:00")
        } else {
            to.clone()
        };
        b.push(" AND started_at <= ").push_bind(to);
    }
    if let Some(m) = &f.material {
        b.push(
            " AND EXISTS (SELECT 1 FROM json_each(job.tools_json) t \
             WHERE lower(json_extract(t.value, '$.material')) = lower(",
        )
        .push_bind(m.clone())
        .push("))");
    }
    if let Some(s) = f.spool_id {
        b.push(
            " AND EXISTS (SELECT 1 FROM json_each(job.tools_json) t \
             WHERE json_extract(t.value, '$.spool_id') = ",
        )
        .push_bind(s)
        .push(")");
    }
    match f.outcome.as_deref() {
        Some("unrated") => {
            b.push(" AND outcome IS NULL AND end_state != 'running'");
        }
        Some("running") => {
            b.push(" AND end_state = 'running'");
        }
        Some(o @ ("good" | "failed" | "cancelled")) => {
            b.push(" AND outcome = ").push_bind(o.to_owned());
        }
        _ => {}
    }
    if let Some(q) = f.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        let esc = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        b.push(" AND file_name LIKE ")
            .push_bind(format!("%{esc}%"))
            .push(" ESCAPE '\\'");
    }
}

/// Matching jobs, newest first, and the total count.
pub async fn list(pool: &SqlitePool, f: &JobFilter) -> Result<(Vec<Job>, i64), AppError> {
    let mut b = QueryBuilder::<Sqlite>::new(format!("SELECT {COLS} FROM job"));
    push_filters(&mut b, f);
    b.push(" ORDER BY started_at DESC, id DESC LIMIT ")
        .push_bind(f.limit.clamp(1, 1000))
        .push(" OFFSET ")
        .push_bind(f.offset.max(0));
    let rows: Vec<JobRow> = b.build_query_as().fetch_all(pool).await.map_err(db)?;

    let mut c = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM job");
    push_filters(&mut c, f);
    let total: i64 = c.build_query_scalar().fetch_one(pool).await.map_err(db)?;
    Ok((rows.into_iter().map(JobRow::into_domain).collect(), total))
}

// ---------------------------------------------------------------------------
// Stats
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct PrinterAgg {
    printer_id: Option<i64>,
    name: String,
    secs: i64,
    jobs: i64,
    good: i64,
    failed: i64,
    cancelled: i64,
    running: i64,
}

#[derive(FromRow)]
struct UsageAgg {
    key: Option<String>,
    spool_id: Option<i64>,
    grams: f64,
    jobs: i64,
}

fn rate(failed: i64, jobs: i64, cancelled: i64, running: i64) -> Option<f64> {
    let base = jobs - cancelled - running;
    (base > 0).then_some(failed as f64 / base as f64)
}

#[derive(FromRow)]
struct FailReasonAgg {
    printer_id: Option<i64>,
    category: Option<String>,
    count: i64,
}

#[derive(FromRow)]
struct FailDayAgg {
    printer_id: Option<i64>,
    date: String,
    failed: i64,
    jobs: i64,
}

#[derive(FromRow)]
struct FailUsageAgg {
    key: String,
    spool_id: Option<i64>,
    failed: i64,
    jobs: i64,
}

/// Stats for jobs started in `[from, to]` (RFC 3339), of one printer or of all.
pub async fn stats(
    pool: &SqlitePool,
    from: &str,
    to: &str,
    printer_id: Option<i64>,
) -> Result<JobStats, AppError> {
    let period_secs = chrono::DateTime::parse_from_rfc3339(to)
        .ok()
        .zip(chrono::DateTime::parse_from_rfc3339(from).ok())
        .map(|(t, f)| (t - f).num_seconds().max(1))
        .unwrap_or(1);

    let per: Vec<PrinterAgg> = sqlx::query_as(
        "SELECT printer_id, MAX(printer_name) AS name, \
           COALESCE(SUM(duration_secs), 0) AS secs, COUNT(*) AS jobs, \
           SUM(CASE WHEN outcome = 'good' THEN 1 ELSE 0 END) AS good, \
           SUM(CASE WHEN outcome = 'failed' THEN 1 ELSE 0 END) AS failed, \
           SUM(CASE WHEN outcome = 'cancelled' THEN 1 ELSE 0 END) AS cancelled, \
           SUM(CASE WHEN end_state = 'running' THEN 1 ELSE 0 END) AS running \
         FROM job WHERE started_at >= ? AND started_at <= ? AND (?3 IS NULL OR printer_id = ?3) \
         GROUP BY printer_id ORDER BY secs DESC, name",
    )
    .bind(from)
    .bind(to)
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;

    let usage_sql = |group: &str| {
        format!(
            "SELECT {group}, ROUND(SUM(COALESCE(json_extract(t.value, '$.grams_used'), 0)), 2) AS grams, \
               COUNT(DISTINCT CASE WHEN COALESCE(json_extract(t.value, '$.grams_used'), 0) > 0 THEN job.id END) AS jobs \
             FROM job, json_each(job.tools_json) t \
             WHERE job.started_at >= ? AND job.started_at <= ? AND job.end_state != 'running' \
               AND (?3 IS NULL OR job.printer_id = ?3) \
             GROUP BY 1, 2 HAVING grams > 0 ORDER BY grams DESC"
        )
    };
    let by_material: Vec<UsageAgg> = sqlx::query_as(sqlx::AssertSqlSafe(usage_sql(
        "COALESCE(upper(json_extract(t.value, '$.material')), 'Unknown') AS key, NULL AS spool_id",
    )))
    .bind(from)
    .bind(to)
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    let by_spool: Vec<UsageAgg> = sqlx::query_as(sqlx::AssertSqlSafe(usage_sql(
        "COALESCE(upper(json_extract(t.value, '$.material')), 'Unknown') AS key, \
         json_extract(t.value, '$.spool_id') AS spool_id",
    )))
    .bind(from)
    .bind(to)
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;

    let fail_reasons: Vec<FailReasonAgg> = sqlx::query_as(
        "SELECT printer_id, fail_category AS category, COUNT(*) AS count FROM job \
         WHERE started_at >= ? AND started_at <= ? AND (?3 IS NULL OR printer_id = ?3) \
           AND outcome = 'failed' AND end_state != 'running' \
         GROUP BY printer_id, fail_category ORDER BY count DESC, category",
    )
    .bind(from)
    .bind(to)
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    // What the failure rate counts, everywhere: ended and not cancelled.
    const RATED: &str = "job.end_state != 'running' AND COALESCE(job.outcome, '') != 'cancelled'";
    let fail_days: Vec<FailDayAgg> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT printer_id, substr(started_at, 1, 10) AS date, \
           SUM(CASE WHEN outcome = 'failed' THEN 1 ELSE 0 END) AS failed, COUNT(*) AS jobs \
         FROM job WHERE started_at >= ? AND started_at <= ? AND (?3 IS NULL OR printer_id = ?3) \
           AND {RATED} \
         GROUP BY printer_id, date ORDER BY date"
    )))
    .bind(from)
    .bind(to)
    .bind(printer_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    // A job counts once per material / spool, however many of its tools used it.
    let fail_usage_sql = |group: &str, only: &str| {
        format!(
            "SELECT key, spool_id, SUM(failed) AS failed, COUNT(*) AS jobs FROM ( \
               SELECT DISTINCT job.id, {group}, (COALESCE(job.outcome, '') = 'failed') AS failed \
               FROM job, json_each(job.tools_json) t \
               WHERE job.started_at >= ? AND job.started_at <= ? \
                 AND (?3 IS NULL OR job.printer_id = ?3) AND {RATED} {only} \
             ) GROUP BY key, spool_id HAVING SUM(failed) > 0 \
             ORDER BY failed DESC, jobs, key, spool_id"
        )
    };
    let mut fails_by = Vec::new();
    for (group, only) in [
        (
            "COALESCE(upper(json_extract(t.value, '$.material')), 'Unknown') AS key, NULL AS spool_id",
            "",
        ),
        (
            "COALESCE(upper(json_extract(t.value, '$.material')), 'Unknown') AS key, \
             json_extract(t.value, '$.spool_id') AS spool_id",
            "AND json_extract(t.value, '$.spool_id') IS NOT NULL",
        ),
    ] {
        let rows: Vec<FailUsageAgg> =
            sqlx::query_as(sqlx::AssertSqlSafe(fail_usage_sql(group, only)))
                .bind(from)
                .bind(to)
                .bind(printer_id)
                .fetch_all(pool)
                .await
                .map_err(db)?;
        fails_by.push(
            rows.into_iter()
                .map(|u| FailUsageStat {
                    key: u.key,
                    spool_id: u.spool_id,
                    failed: u.failed,
                    jobs: u.jobs,
                })
                .collect::<Vec<_>>(),
        );
    }
    let fails_by_spool = fails_by.pop().unwrap_or_default();
    let fails_by_material = fails_by.pop().unwrap_or_default();

    let mut out = JobStats {
        from: from.to_owned(),
        to: to.to_owned(),
        hours: 0.0,
        jobs: 0,
        good: 0,
        failed: 0,
        cancelled: 0,
        unrated: 0,
        success_rate: None,
        grams: 0.0,
        printers: Vec::with_capacity(per.len()),
        by_material: Vec::new(),
        by_spool: Vec::new(),
        fail_reasons: fail_reasons
            .into_iter()
            .map(|r| FailReasonStat {
                printer_id: r.printer_id,
                category: r.category.as_deref().and_then(FailCategory::parse),
                count: r.count,
            })
            .collect(),
        fail_days: fail_days
            .into_iter()
            .map(|d| FailDayStat {
                printer_id: d.printer_id,
                date: d.date,
                failed: d.failed,
                jobs: d.jobs,
            })
            .collect(),
        fails_by_material,
        fails_by_spool,
    };
    let mut running = 0;
    for p in per {
        let hours = p.secs as f64 / 3600.0;
        out.hours += hours;
        out.jobs += p.jobs;
        out.good += p.good;
        out.failed += p.failed;
        out.cancelled += p.cancelled;
        running += p.running;
        out.unrated += p.jobs - p.good - p.failed - p.cancelled - p.running;
        out.printers.push(PrinterStats {
            printer_id: p.printer_id,
            name: p.name,
            hours: round2(hours),
            jobs: p.jobs,
            good: p.good,
            failed: p.failed,
            cancelled: p.cancelled,
            failure_rate: round4(rate(p.failed, p.jobs, p.cancelled, p.running).unwrap_or(0.0)),
            utilization_pct: round2((p.secs as f64 / period_secs as f64 * 100.0).min(100.0)),
        });
    }
    out.hours = round2(out.hours);
    out.success_rate = rate(out.failed, out.jobs, out.cancelled, running).map(|r| round4(1.0 - r));
    out.by_material = by_material
        .into_iter()
        .map(|u| UsageStat {
            key: u.key.unwrap_or_else(|| "Unknown".into()),
            spool_id: None,
            grams: u.grams,
            jobs: u.jobs,
        })
        .collect();
    // `+ 0.0`: an empty f64 sum is -0.0.
    out.grams = round2(out.by_material.iter().map(|u| u.grams).sum::<f64>() + 0.0);
    out.by_spool = by_spool
        .into_iter()
        .map(|u| UsageStat {
            key: u.key.unwrap_or_else(|| "Unknown".into()),
            spool_id: u.spool_id,
            grams: u.grams,
            jobs: u.jobs,
        })
        .collect();
    Ok(out)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ForemanDb;

    async fn setup() -> (ForemanDb, tempfile::TempDir) {
        let tmp = tempfile::TempDir::new().expect("tmp");
        let db = ForemanDb::connect(&tmp.path().join("j.db"))
            .await
            .expect("db");
        for (id, name) in [(1, "Alpha"), (2, "Bravo")] {
            sqlx::query(
                "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
                 VALUES (?, ?, 'moonraker', '[]', 'x', 'x')",
            )
            .bind(id)
            .bind(name)
            .execute(&db.pool)
            .await
            .expect("printer");
        }
        (db, tmp)
    }

    fn tool(material: &str, grams: f64, spool: Option<i64>) -> JobTool {
        JobTool {
            index: 0,
            material: Some(material.into()),
            grams_planned: Some(grams),
            spool_id: spool,
            ..Default::default()
        }
    }

    /// Open + close a job that started at `started` and ran `secs`, used `frac`.
    #[allow(clippy::too_many_arguments)]
    async fn job(
        pool: &SqlitePool,
        printer: i64,
        file: &str,
        started: &str,
        secs: i64,
        tools: Vec<JobTool>,
        end: JobEnd,
        outcome: Option<JobOutcome>,
    ) -> i64 {
        let j = open(
            pool,
            &NewJob {
                printer_id: printer,
                printer_name: if printer == 1 { "Alpha" } else { "Bravo" }.into(),
                file_name: file.into(),
                usage_reporter: "foreman".into(),
                tools: tools.clone(),
                ..Default::default()
            },
        )
        .await
        .expect("open");
        let frac = if end == JobEnd::Complete { 1.0 } else { 0.5 };
        let used: Vec<JobTool> = tools
            .into_iter()
            .map(|mut t| {
                t.grams_used = t.grams_planned.map(|g| g * frac);
                t
            })
            .collect();
        assert!(close(
            pool,
            j.id,
            &JobClose {
                end,
                duration_secs: Some(secs),
                error: None,
                outcome,
                tools: used,
                progress_confirmed: None,
                outcome_confirmed: None,
            },
        )
        .await
        .expect("close"));
        sqlx::query("UPDATE job SET started_at = ? WHERE id = ?")
            .bind(started)
            .bind(j.id)
            .execute(pool)
            .await
            .expect("backdate");
        j.id
    }

    async fn seed(pool: &SqlitePool) -> [i64; 5] {
        [
            job(
                pool,
                1,
                "cube.gcode",
                "2026-11-01T10:00:00+00:00",
                3600,
                vec![tool("PLA", 20.0, Some(7))],
                JobEnd::Complete,
                Some(JobOutcome::Good),
            )
            .await,
            job(
                pool,
                1,
                "hinge.gcode",
                "2026-11-02T10:00:00+00:00",
                1800,
                vec![tool("PETG", 10.0, Some(8))],
                JobEnd::Error,
                Some(JobOutcome::Failed),
            )
            .await,
            job(
                pool,
                2,
                "benchy.gcode",
                "2026-11-03T10:00:00+00:00",
                7200,
                vec![tool("pla", 30.0, Some(7))],
                JobEnd::Complete,
                None,
            )
            .await,
            job(
                pool,
                2,
                "bracket.gcode",
                "2026-11-04T10:00:00+00:00",
                600,
                vec![tool("PLA", 8.0, None)],
                JobEnd::Cancelled,
                Some(JobOutcome::Cancelled),
            )
            .await,
            // Outside the stats window.
            job(
                pool,
                1,
                "old.gcode",
                "2026-10-01T10:00:00+00:00",
                3600,
                vec![tool("ABS", 50.0, Some(9))],
                JobEnd::Complete,
                Some(JobOutcome::Good),
            )
            .await,
        ]
    }

    fn f() -> JobFilter {
        JobFilter {
            limit: 100,
            ..Default::default()
        }
    }

    async fn files(pool: &SqlitePool, f: JobFilter) -> Vec<String> {
        let (jobs, total) = list(pool, &f).await.expect("list");
        assert_eq!(total as usize, jobs.len());
        jobs.into_iter().map(|j| j.file_name).collect()
    }

    #[tokio::test]
    async fn history_filters() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        seed(p).await;
        // Newest first.
        assert_eq!(
            files(p, f()).await,
            [
                "bracket.gcode",
                "benchy.gcode",
                "hinge.gcode",
                "cube.gcode",
                "old.gcode"
            ]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    printer_id: Some(2),
                    ..f()
                }
            )
            .await,
            ["bracket.gcode", "benchy.gcode"]
        );
        // Material is case-insensitive.
        assert_eq!(
            files(
                p,
                JobFilter {
                    material: Some("PLA".into()),
                    ..f()
                }
            )
            .await,
            ["bracket.gcode", "benchy.gcode", "cube.gcode"]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    spool_id: Some(7),
                    ..f()
                }
            )
            .await,
            ["benchy.gcode", "cube.gcode"]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    outcome: Some("failed".into()),
                    ..f()
                }
            )
            .await,
            ["hinge.gcode"]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    outcome: Some("unrated".into()),
                    ..f()
                }
            )
            .await,
            ["benchy.gcode"]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    outcome: Some("cancelled".into()),
                    ..f()
                }
            )
            .await,
            ["bracket.gcode"]
        );
        // Date range: bare `to` date includes that whole day.
        assert_eq!(
            files(
                p,
                JobFilter {
                    from: Some("2026-11-02T00:00:00+00:00".into()),
                    to: Some("2026-11-03".into()),
                    ..f()
                }
            )
            .await,
            ["benchy.gcode", "hinge.gcode"]
        );
        assert_eq!(
            files(
                p,
                JobFilter {
                    q: Some("ben".into()),
                    ..f()
                }
            )
            .await,
            ["benchy.gcode"]
        );
        // LIKE wildcards in the search are literal.
        assert!(files(
            p,
            JobFilter {
                q: Some("%".into()),
                ..f()
            }
        )
        .await
        .is_empty());
        // Combined + paging.
        let (page, total) = list(
            p,
            &JobFilter {
                limit: 2,
                offset: 1,
                ..f()
            },
        )
        .await
        .expect("page");
        assert_eq!(total, 5);
        assert_eq!(
            page.iter()
                .map(|j| j.file_name.as_str())
                .collect::<Vec<_>>(),
            ["benchy.gcode", "hinge.gcode"]
        );
    }

    #[tokio::test]
    async fn rate_and_delete() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        let [_, hinge, benchy, ..] = seed(p).await;
        let j = set_outcome(p, benchy, JobOutcome::Failed, Some(" spaghetti "), None)
            .await
            .expect("rate");
        assert_eq!(j.outcome, Some(JobOutcome::Failed));
        assert_eq!(j.fail_reason.as_deref(), Some("spaghetti"));
        assert_eq!(j.fail_category, Some(FailCategory::Spaghetti));
        // A picked category drops an old button's text and keeps a real note.
        let picked = Some(FailCategory::Adhesion);
        let j = set_outcome(p, benchy, JobOutcome::Failed, Some("spaghetti"), picked)
            .await
            .expect("rate");
        assert_eq!((j.fail_reason, j.fail_category), (None, picked));
        let j = set_outcome(p, benchy, JobOutcome::Failed, Some("fan died"), picked)
            .await
            .expect("rate");
        assert_eq!(j.fail_reason.as_deref(), Some("fan died"));
        // Good clears both.
        let j = set_outcome(p, benchy, JobOutcome::Good, Some("x"), picked)
            .await
            .expect("rate");
        assert_eq!((j.fail_reason, j.fail_category), (None, None));
        delete(p, hinge).await.expect("delete");
        assert!(matches!(get(p, hinge).await, Err(AppError::NotFound(_))));
        assert!(matches!(delete(p, hinge).await, Err(AppError::NotFound(_))));
    }

    #[tokio::test]
    async fn migration_maps_old_reasons_like_classify() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        let [_, _, benchy, ..] = seed(p).await;
        let sql = include_str!("../../migrations/0030_fail_category.sql");
        let backfill = &sql[sql.find("UPDATE job").expect("backfill")..];
        for reason in [
            "adhesion",
            "Spaghetti!",
            "layer shift",
            "clog",
            "warping",
            "other",
            "filament runout",
            "spool tangle",
            "power cut",
            "lost connection",
            "I cancelled it",
            "came off the bed",
            "nozzle jam",
            "bed mesh wrong",
            "",
        ] {
            sqlx::query(
                "UPDATE job SET outcome = 'failed', fail_reason = ?, fail_category = NULL \
                 WHERE id = ?",
            )
            .bind(reason)
            .bind(benchy)
            .execute(p)
            .await
            .expect("set");
            sqlx::query(sqlx::AssertSqlSafe(backfill.to_owned()))
                .execute(p)
                .await
                .expect("backfill");
            let got = get(p, benchy).await.expect("job").fail_category;
            assert_eq!(got, FailCategory::classify(reason), "{reason:?}");
        }
    }

    #[tokio::test]
    async fn failure_statistics() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        let [_, hinge, benchy, ..] = seed(p).await;
        set_outcome(p, hinge, JobOutcome::Failed, Some("clog"), None)
            .await
            .expect("rate");
        set_outcome(p, benchy, JobOutcome::Failed, None, None)
            .await
            .expect("rate");
        let (from, to) = ("2026-11-01T00:00:00+00:00", "2026-11-05T00:00:00+00:00");
        let s = stats(p, from, to, None).await.expect("stats");
        let mut reasons: Vec<_> = s
            .fail_reasons
            .iter()
            .map(|r| (r.printer_id, r.category, r.count))
            .collect();
        reasons.sort_by_key(|r| r.0);
        assert_eq!(
            reasons,
            [
                (Some(1), Some(FailCategory::UnderExtrusion), 1),
                (Some(2), None, 1)
            ]
        );
        // Every ended, not-cancelled job is in the rate's base.
        let total: (i64, i64) = s
            .fail_days
            .iter()
            .fold((0, 0), |a, d| (a.0 + d.failed, a.1 + d.jobs));
        assert_eq!(total, (2, 3));
        assert_eq!(s.fails_by_material.iter().map(|u| u.failed).sum::<i64>(), 2);
        assert!(s.fails_by_spool.iter().all(|u| u.spool_id.is_some()));

        let one = stats(p, from, to, Some(2)).await.expect("one");
        assert_eq!(one.printers.len(), 1);
        assert_eq!((one.jobs, one.failed), (2, 1));
        assert!(one.fail_reasons.iter().all(|r| r.printer_id == Some(2)));
        assert!(one.fail_days.iter().all(|d| d.printer_id == Some(2)));
    }

    #[tokio::test]
    async fn stats_arithmetic() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        seed(p).await;
        // 2026-11-01 .. 2026-11-05 = 4 days = 96 h.
        let s = stats(
            p,
            "2026-11-01T00:00:00+00:00",
            "2026-11-05T00:00:00+00:00",
            None,
        )
        .await
        .expect("stats");
        assert_eq!(s.jobs, 4);
        assert_eq!((s.good, s.failed, s.cancelled, s.unrated), (1, 1, 1, 1));
        // 3600 + 1800 + 7200 + 600 s = 13200 s = 3.67 h.
        assert_eq!(s.hours, 3.67);
        // Failure rate base excludes cancelled: 1 failed of 3 → success 0.6667.
        assert_eq!(s.success_rate, Some(0.6667));
        // Used grams: 20 + 10×0.5 + 30 + 8×0.5 = 59.
        assert_eq!(s.grams, 59.0);

        let alpha = s
            .printers
            .iter()
            .find(|x| x.printer_id == Some(1))
            .expect("alpha");
        assert_eq!((alpha.jobs, alpha.good, alpha.failed), (2, 1, 1));
        assert_eq!(alpha.hours, 1.5);
        assert_eq!(alpha.failure_rate, 0.5);
        // 5400 s of 345600 s = 1.5625 %.
        assert_eq!(alpha.utilization_pct, 1.56);
        let bravo = s
            .printers
            .iter()
            .find(|x| x.printer_id == Some(2))
            .expect("bravo");
        assert_eq!((bravo.jobs, bravo.cancelled), (2, 1));
        assert_eq!(bravo.hours, 2.17);
        // 0 failed of 1 (benchy; bracket cancelled).
        assert_eq!(bravo.failure_rate, 0.0);
        // Sorted by hours: Bravo first.
        assert_eq!(s.printers[0].name, "Bravo");

        let mat: Vec<(&str, f64)> = s
            .by_material
            .iter()
            .map(|u| (u.key.as_str(), u.grams))
            .collect();
        assert_eq!(mat, [("PLA", 54.0), ("PETG", 5.0)]);
        let spool: Vec<(Option<i64>, f64, i64)> = s
            .by_spool
            .iter()
            .map(|u| (u.spool_id, u.grams, u.jobs))
            .collect();
        assert_eq!(
            spool,
            [(Some(7), 50.0, 2), (Some(8), 5.0, 1), (None, 4.0, 1)]
        );

        // A job that used 0 g of a spool does not count as a job for it.
        job(
            p,
            1,
            "aborted.gcode",
            "2026-11-04T12:00:00+00:00",
            60,
            vec![JobTool {
                grams_used: Some(0.0),
                ..tool("PLA", 0.0, Some(7))
            }],
            JobEnd::Cancelled,
            Some(JobOutcome::Cancelled),
        )
        .await;
        let s2 = stats(
            p,
            "2026-11-01T00:00:00+00:00",
            "2026-11-05T00:00:00+00:00",
            None,
        )
        .await
        .expect("stats");
        let s7 = s2
            .by_spool
            .iter()
            .find(|u| u.spool_id == Some(7))
            .expect("#7");
        assert_eq!((s7.grams, s7.jobs), (50.0, 2));

        // Empty period.
        let e = stats(
            p,
            "2025-01-01T00:00:00+00:00",
            "2025-01-02T00:00:00+00:00",
            None,
        )
        .await
        .expect("empty");
        assert_eq!((e.jobs, e.hours, e.grams), (0, 0.0, 0.0));
        assert!(e.grams.is_sign_positive(), "no -0.0 in the JSON");
        assert_eq!(e.success_rate, None);
        assert!(e.printers.is_empty());
    }

    #[tokio::test]
    async fn database_refuses_a_second_open_job_for_a_printer() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        let nj = NewJob {
            printer_id: 1,
            printer_name: "Alpha".into(),
            file_name: "a.gcode".into(),
            usage_reporter: "foreman".into(),
            ..Default::default()
        };
        let (a, created_a) = open_exclusive(p, &nj).await.expect("first");
        let (b, created_b) = open_exclusive(p, &nj).await.expect("second");
        assert!(created_a && !created_b);
        assert_eq!(a.id, b.id, "second open attaches to the first");
        // Raw insert: the constraint itself, not just the Rust path.
        let raw = sqlx::query(
            "INSERT INTO job (printer_id, printer_name, file_name, started_at) \
             VALUES (1, 'Alpha', 'x', 'now')",
        )
        .execute(p)
        .await;
        assert!(
            raw.is_err(),
            "unique index must refuse a second running job"
        );
        // Once closed, a new job may open.
        close(
            p,
            a.id,
            &JobClose {
                end: JobEnd::Complete,
                duration_secs: Some(1),
                error: None,
                outcome: None,
                tools: vec![],
                progress_confirmed: None,
                outcome_confirmed: None,
            },
        )
        .await
        .expect("close");
        let (c, created_c) = open_exclusive(p, &nj).await.expect("third");
        assert!(created_c && c.id != a.id);
    }

    #[tokio::test]
    async fn close_and_claim_happen_once() {
        let (db, _t) = setup().await;
        let p = &db.pool;
        let j = open(
            p,
            &NewJob {
                printer_id: 1,
                printer_name: "Alpha".into(),
                file_name: "x.gcode".into(),
                usage_reporter: "foreman".into(),
                ..Default::default()
            },
        )
        .await
        .expect("open");
        assert_eq!(
            running_for_printer(p, 1).await.expect("q").map(|x| x.id),
            Some(j.id)
        );
        let c = JobClose {
            end: JobEnd::Complete,
            duration_secs: Some(1),
            error: None,
            outcome: None,
            tools: vec![],
            progress_confirmed: Some(1.0),
            outcome_confirmed: Some(OutcomeConfirmed::Finished),
        };
        assert!(close(p, j.id, &c).await.expect("close"));
        assert!(!close(p, j.id, &c).await.expect("close again"));
        assert!(running_for_printer(p, 1).await.expect("q").is_none());
        assert!(claim_deduction(p, j.id).await.expect("claim"));
        assert!(!claim_deduction(p, j.id).await.expect("claim again"));
    }
}
