//! Filament engine, server side (doc 11).
//!
//! Foreman deducts for a job only when it is the job's reporter (`foreman_progress`,
//! `foreman_stream`, `end_only`); a `host_live` job is reported by the printer host and
//! Foreman never deducts for it. Every deduction is a row of the usage ledger
//! (migration 0028) with a unique key, so it happens exactly once whatever restarts or
//! duplicate events do; Spoolman's used weight is brought to the ledger by
//! [`apply_row`], which pushes only what has not been pushed yet.
//!
//! - [`on_progress`]: while printing, deduct live in steps of 1 g or 1 %.
//! - [`settle_job`]: when the job ends, bring the tool to its closing range.
//! - [`start`]: catch up after a restart and listen for the host's `/use` calls and
//!   direct weight edits on the Spoolman API (measured rows, reweighs).

use std::{collections::HashMap, sync::Arc};

use foreman_core::{
    domain::{Job, JobEnd, JobTool, OutcomeConfirmed},
    error::AppError,
    events::{AttentionItemEvent, ServerEvent},
    host_spool::FilamentUsage,
    repo::{
        self,
        usage_ledger::{self as ledger, LedgerKind, LedgerRow},
    },
    usage::{
        closing_plan, enough, is_wide, live_step_grams, remaining_range, used_range, Basis,
        Closing, EndFacts, Enough, Range, UsageSettings,
    },
};
use serde_json::{Map, Value};
use sqlx::SqlitePool;
use tokio::sync::{broadcast, mpsc};
use tracing::{debug, info, warn};

use crate::scheduler::SchedEnv;

/// `setting` key for the error margins and the reweigh thresholds.
pub const SETTINGS_KEY: &str = "usage.settings";

/// Attention kinds.
pub const KIND_ATTRIBUTE: &str = "usage_attribute";
pub const KIND_WIDE: &str = "usage_wide";
pub const KIND_POINT_AT_FOREMAN: &str = "usage_point_at_foreman";

pub async fn load_settings(pool: &SqlitePool) -> UsageSettings {
    match repo::setting::get(pool, SETTINGS_KEY).await {
        Ok(Some(raw)) => serde_json::from_str::<UsageSettings>(&raw)
            .map(UsageSettings::sanitised)
            .unwrap_or_default(),
        _ => UsageSettings::default(),
    }
}

pub async fn save_settings(
    pool: &SqlitePool,
    s: &UsageSettings,
) -> Result<UsageSettings, AppError> {
    let s = s.sanitised();
    let raw = serde_json::to_string(&s).map_err(|e| AppError::Internal(e.to_string()))?;
    repo::setting::set(pool, SETTINGS_KEY, &raw).await?;
    Ok(s)
}

/// Who reported a job (rows from before `usage_source` was recorded fall back to the
/// reporter name).
pub fn usage_of(job: &Job) -> FilamentUsage {
    match job.usage_source.as_deref() {
        Some("host_live") => FilamentUsage::HostLive,
        Some("foreman_stream") => FilamentUsage::ForemanStream,
        Some("foreman_progress") => FilamentUsage::ForemanProgress,
        Some("end_only") => FilamentUsage::EndOnly,
        Some("none") => FilamentUsage::None,
        _ => match job.usage_reporter.as_str() {
            "moonraker" | "octoprint" => FilamentUsage::HostLive,
            "none" => FilamentUsage::None,
            _ => FilamentUsage::ForemanProgress,
        },
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round_range(r: Range) -> Range {
    Range {
        best: round2(r.best),
        min: round2(r.min),
        max: round2(r.max),
    }
}

/// Push what a row holds into Spoolman: only the grams not pushed yet, then remember.
/// A failed push leaves the row pending (retried at start-up and at the next job).
pub async fn apply_row(pool: &SqlitePool, env: &dyn SchedEnv, row: &LedgerRow) -> bool {
    let delta = row.range.best - row.applied_best;
    if delta.abs() < 1e-9 {
        return true;
    }
    match env.deduct(row.spool_id, delta).await {
        Ok(()) => match ledger::mark_applied(pool, row.id, row.range.best).await {
            Ok(()) => {
                info!(
                    spool = row.spool_id,
                    grams = delta,
                    kind = row.kind.as_str(),
                    job = ?row.job_id,
                    "filament deducted"
                );
                true
            }
            Err(e) => {
                warn!(row = row.id, "ledger: could not mark applied: {e}");
                false
            }
        },
        Err(e) => {
            warn!(
                spool = row.spool_id,
                grams = delta,
                "filament deduction failed (kept in the ledger, retried): {e}"
            );
            false
        }
    }
}

/// Retry every row Spoolman has not fully received (after a crash or an outage).
pub async fn apply_pending(pool: &SqlitePool, env: &dyn SchedEnv) -> Result<usize, AppError> {
    let mut spools = std::collections::BTreeSet::new();
    let mut done = 0;
    for row in ledger::pending(pool).await? {
        if apply_row(pool, env, &row).await {
            done += 1;
            spools.insert(row.spool_id);
        }
    }
    for s in spools {
        if let Err(e) = env.settle_spool_range(s).await {
            debug!(spool = s, "refresh range: {e}");
        }
    }
    Ok(done)
}

/// A job tool Foreman deducts for: a spool and a plan.
fn deductible(t: &JobTool) -> Option<(i64, f64)> {
    let spool = t.spool_id?;
    let est = t.grams_planned.filter(|g| *g > 0.0)?;
    Some((spool, est))
}

/// While a `foreman_progress` job prints: deduct live in steps of 1 g or 1 % of the
/// tool's estimate, whichever is larger. The range while it prints is "nothing … all of
/// the estimate", the best guess follows the tool's own share of its filament when the
/// driver knows it (`tool_progress`), else the print's progress.
pub async fn on_progress(
    pool: &SqlitePool,
    env: &dyn SchedEnv,
    printer_id: i64,
    progress: f64,
    tool_progress: &[f64],
) -> Result<(), AppError> {
    let Some(job) = repo::job::running_for_printer(pool, printer_id).await? else {
        return Ok(());
    };
    if usage_of(&job) != FilamentUsage::ForemanProgress || job.file_id.is_none() {
        return Ok(());
    }
    let s = load_settings(pool).await;
    for t in &job.tools {
        let Some((spool, est)) = deductible(t) else {
            continue;
        };
        let p = tool_progress
            .get(t.index as usize)
            .copied()
            .unwrap_or(progress)
            .clamp(0.0, 1.0);
        let range = round_range(used_range(est, Basis::Printing { progress: p }, &s));
        let have = ledger::live_of(pool, job.id, t.index).await?;
        let from = have.as_ref().map(|r| r.range.best).unwrap_or(0.0);
        if range.best - from < live_step_grams(est) {
            continue;
        }
        let row = ledger::upsert_live(pool, job.id, t.index, spool, range).await?;
        if apply_row(pool, env, &row).await {
            if let Err(e) = env.refresh_spool_range(spool).await {
                debug!(spool, "refresh range: {e}");
            }
        }
    }
    Ok(())
}

/// What the printer said when the job ended, for [`settle_job`].
#[derive(Debug, Clone, Default)]
pub struct EndReport {
    pub facts: Option<EndFacts>,
    /// Grams Foreman counted from the stream, per tool index.
    pub measured: HashMap<u32, f64>,
    /// Share of its filament each tool had used, when the driver knows it.
    pub tool_progress: Vec<f64>,
}

/// Close a job's deductions, exactly once: write each tool's closing row (the
/// correction from its live total to the final range), push both to Spoolman and set
/// the job's `deduct_state`. `tools` are the job's tools as closed (planned grams
/// filled in). Safe to run again after a crash: keyed rows are never written twice.
pub async fn settle_job(
    pool: &SqlitePool,
    env: &dyn SchedEnv,
    job: &Job,
    mut tools: Vec<JobTool>,
    report: &EndReport,
) -> Result<(), AppError> {
    let state = repo::job::deduct_state(pool, job.id).await?;
    if matches!(state.as_str(), "done" | "skipped") {
        info!(job = job.id, "deduction already settled; not again");
        return Ok(());
    }
    // "pending" is a crash between the claim and the end: keyed rows make a rerun safe.
    if state == "none" && !repo::job::claim_deduction(pool, job.id).await? {
        return Ok(());
    }
    let usage = usage_of(job);
    if matches!(usage, FilamentUsage::HostLive | FilamentUsage::None) {
        info!(
            job = job.id,
            usage = usage.as_str(),
            "filament use not Foreman's to deduct"
        );
        return repo::job::finish_deduction(pool, job.id, &tools, "skipped").await;
    }
    let Some(base) = report.facts else {
        return repo::job::finish_deduction(pool, job.id, &tools, "skipped").await;
    };
    // A print Foreman did not send: recorded, nothing deducted. Which spool it used, and
    // roughly how much, is the owner's to say (`attribute`).
    if job.file_id.is_none() {
        info!(
            job = job.id,
            "print started outside Foreman; nothing deducted until the owner says which spool"
        );
        return repo::job::finish_deduction(pool, job.id, &tools, "skipped").await;
    }
    let s = load_settings(pool).await;
    let mut touched = std::collections::BTreeSet::new();
    for t in tools.iter_mut() {
        let Some((spool, est)) = deductible(t) else {
            continue;
        };
        let mut f = base;
        f.measured_grams = report.measured.get(&t.index).copied();
        if let Some(p) = report.tool_progress.get(t.index as usize) {
            f.progress = Some(*p);
            f.last_progress = Some(*p);
        }
        let Some((fin, closing)) = closing_plan(est, &f, &s) else {
            continue;
        };
        let fin = round_range(fin);
        let kind = match closing {
            Closing::Reconcile => LedgerKind::Reconcile,
            Closing::Stop => LedgerKind::Stop,
            Closing::Measured => LedgerKind::Measured,
        };
        // The live row already took part of it; the closing row is the correction.
        let live = ledger::live_of(pool, job.id, t.index).await?;
        if let Some(l) = &live {
            apply_row(pool, env, l).await;
        }
        let corr = match &live {
            Some(l) => Range {
                best: round2(fin.best - l.range.best),
                min: round2(fin.min - l.range.min),
                max: round2(fin.max - l.range.max),
            },
            None => fin,
        };
        let key = ledger::key(job.id, t.index, kind);
        let row =
            match ledger::insert_once(pool, &key, Some(job.id), t.index, spool, kind, corr, None)
                .await?
            {
                Some(r) => r,
                None => {
                    info!(job = job.id, tool = t.index, "closing row already written");
                    match ledger::for_job(pool, job.id)
                        .await?
                        .into_iter()
                        .find(|r| r.key.as_deref() == Some(key.as_str()))
                    {
                        Some(r) => r,
                        None => continue,
                    }
                }
            };
        apply_row(pool, env, &row).await;
        t.grams_deducted = fin.best;
        touched.insert(spool);
    }
    for spool in touched {
        if let Err(e) = env.settle_spool_range(spool).await {
            debug!(spool, "refresh range: {e}");
        }
    }
    repo::job::finish_deduction(pool, job.id, &tools, "done").await
}

/// Facts for a job closed earlier whose settlement a crash cut short: rebuilt from the
/// job row (best effort for a stream: the counted grams the row kept).
pub fn report_from_row(job: &Job) -> EndReport {
    let usage = usage_of(job);
    let mut measured = HashMap::new();
    if usage == FilamentUsage::ForemanStream {
        for t in &job.tools {
            if let Some(g) = t.grams_used {
                measured.insert(t.index, g);
            }
        }
    }
    EndReport {
        facts: Some(EndFacts {
            usage,
            end: job.end,
            confirmed: job.outcome_confirmed.unwrap_or(OutcomeConfirmed::Unknown),
            progress: job.progress_confirmed,
            last_progress: job.progress_confirmed,
            measured_grams: None,
        }),
        measured,
        tool_progress: Vec::new(),
    }
}

/// After a restart: settle jobs that ended but never finished settling, and push rows
/// Spoolman has not received.
pub async fn recover(pool: &SqlitePool, env: &dyn SchedEnv) {
    let stuck: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM job WHERE end_state <> 'running' AND deduct_state = 'pending' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for id in stuck {
        match repo::job::get(pool, id).await {
            Ok(job) if job.end != JobEnd::Running => {
                let report = report_from_row(&job);
                let tools = job.tools.clone();
                match settle_job(pool, env, &job, tools, &report).await {
                    Ok(()) => info!(job = id, "settled a job a restart had interrupted"),
                    Err(e) => warn!(job = id, "settle after restart: {e}"),
                }
            }
            _ => {}
        }
    }
    match apply_pending(pool, env).await {
        Ok(n) if n > 0 => info!(rows = n, "ledger rows pushed to Spoolman after start"),
        Ok(_) => {}
        Err(e) => warn!("ledger catch-up: {e}"),
    }
}

// ---------------------------------------------------------------------------
// Spool ranges
// ---------------------------------------------------------------------------

fn enc_num(v: f64) -> Value {
    Value::String(round2(v).to_string())
}

pub use foreman_core::usage::range_from_extra;

/// Recompute a spool's range from the ledger and write it to the spool's extra fields.
pub async fn refresh_range(
    pool: &SqlitePool,
    sm: &crate::tracking::Spoolman,
    spool_id: i64,
) -> Result<Range, AppError> {
    let spool = spoolman_rs::db::spool::find_by_id(&sm.db.pool, spool_id)
        .await
        .map_err(|e| AppError::NotFound(format!("spool {spool_id}: {e}")))?;
    let Some(best) = spool.remaining_weight else {
        return Ok(Range::exact(0.0));
    };
    let entries = ledger::entries_since_reweigh(pool, spool_id).await?;
    let range = remaining_range(best, &entries);
    let mut values = Map::new();
    if range.spread() > 0.0005 {
        values.insert("remaining_min".into(), enc_num(range.min));
        values.insert("remaining_max".into(), enc_num(range.max));
    } else {
        values.insert("remaining_min".into(), Value::Null);
        values.insert("remaining_max".into(), Value::Null);
    }
    spoolman_rs::db::extra_field::set_values(
        &sm.db.pool,
        "spool_field",
        "spool_id",
        spool_id,
        &values,
    )
    .await
    .map_err(|e| AppError::Internal(format!("spool range: {e}")))?;
    if let Ok(fresh) = spoolman_rs::db::spool::find_by_id(&sm.db.pool, spool_id).await {
        spoolman_rs::ws::broadcast(&sm.event_tx, "updated", "spool", spool_id, &fresh);
    }
    Ok(range)
}

/// [`refresh_range`], then ask for a reweigh when the range has grown too wide.
pub async fn refresh_and_check(
    pool: &SqlitePool,
    sm: &crate::tracking::Spoolman,
    bus: &broadcast::Sender<ServerEvent>,
    spool_id: i64,
) -> Result<(), AppError> {
    let range = refresh_range(pool, sm, spool_id).await?;
    check_wide(pool, bus, spool_id, &format!("Spool #{spool_id}"), &range).await;
    Ok(())
}

/// Raise or clear the "wide range" Attention item for a spool.
pub async fn check_wide(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    spool_id: i64,
    label: &str,
    range: &Range,
) {
    let s = load_settings(pool).await;
    let kind = format!("{KIND_WIDE}:{spool_id}");
    if is_wide(range, &s) {
        let title = format!(
            "{label}: about {:.0} g left, could be {:.0}-{:.0} g - reweigh it",
            range.best, range.min, range.max
        );
        raise(pool, bus, None, &kind, &title, None, None).await;
    } else {
        clear(pool, bus, None, &kind).await;
    }
}

/// A reweigh: the spool now holds `remaining` grams. The ledger gets a `reweigh` row
/// whose delta takes used weight to the new value, and the range starts again at 0.
pub async fn reweigh(
    pool: &SqlitePool,
    sm: &crate::tracking::Spoolman,
    spool_id: i64,
    remaining: f64,
) -> Result<Range, AppError> {
    if !remaining.is_finite() || remaining < 0.0 {
        return Err(AppError::InvalidInput(
            "remaining weight must be 0 or more".into(),
        ));
    }
    let spool = spoolman_rs::db::spool::find_by_id(&sm.db.pool, spool_id)
        .await
        .map_err(|e| AppError::NotFound(format!("spool {spool_id}: {e}")))?;
    let current = spool
        .remaining_weight
        .ok_or_else(|| AppError::InvalidInput("this spool has no starting weight".into()))?;
    // used_weight rises by (current - remaining): a negative delta when it weighs more.
    let delta = round2(current - remaining);
    let after = spoolman_rs::db::spool::use_weight(&sm.db.pool, spool_id, delta)
        .await
        .map_err(|e| AppError::Internal(format!("reweigh: {e}")))?;
    let moved = after.used_weight - spool.used_weight;
    ledger::add_applied(
        pool,
        None,
        0,
        spool_id,
        LedgerKind::Reweigh,
        Range::exact(moved),
        Some("reweighed"),
    )
    .await?;
    refresh_range(pool, sm, spool_id).await
}

// ---------------------------------------------------------------------------
// The host's /use calls and direct edits on the Spoolman API
// ---------------------------------------------------------------------------

enum HookEvent {
    Used { spool: i64, before: f64, after: f64 },
    Set { spool: i64, before: f64, after: f64 },
}

struct LedgerHook(mpsc::UnboundedSender<HookEvent>);

impl spoolman_rs::state::UsageHook for LedgerHook {
    fn used(&self, spool_id: i64, before: f64, after: f64) {
        let _ = self.0.send(HookEvent::Used {
            spool: spool_id,
            before,
            after,
        });
    }

    fn set(&self, spool_id: i64, before: f64, after: f64) {
        let _ = self.0.send(HookEvent::Set {
            spool: spool_id,
            before,
            after,
        });
    }
}

/// A `/use` call (Moonraker, OctoPrint-Spoolman): measured, with the small error.
pub async fn record_use(
    pool: &SqlitePool,
    spool: i64,
    before: f64,
    after: f64,
) -> Result<(), AppError> {
    let delta = after - before;
    if delta.abs() < 1e-9 {
        return Ok(());
    }
    let s = load_settings(pool).await;
    let range = if delta > 0.0 {
        used_range(0.0, Basis::Measured { grams: delta }, &s)
    } else {
        Range::exact(delta)
    };
    ledger::add_applied(
        pool,
        None,
        0,
        spool,
        LedgerKind::Measured,
        range,
        Some("reported by the printer host"),
    )
    .await?;
    Ok(())
}

/// A weight edited directly (PATCH `remaining_weight`, the measure call): a reweigh.
pub async fn record_set(
    pool: &SqlitePool,
    spool: i64,
    before: f64,
    after: f64,
) -> Result<(), AppError> {
    ledger::add_applied(
        pool,
        None,
        0,
        spool,
        LedgerKind::Reweigh,
        Range::exact(after - before),
        Some("weight set on the Spoolman API"),
    )
    .await?;
    Ok(())
}

/// Start-up: settle what a restart interrupted, then listen to the Spoolman API.
pub fn start(
    pool: SqlitePool,
    env: Arc<dyn SchedEnv>,
    sm: Option<crate::tracking::Spoolman>,
    bus: Arc<broadcast::Sender<ServerEvent>>,
) {
    tokio::spawn({
        let (pool, env) = (pool.clone(), Arc::clone(&env));
        async move { recover(&pool, env.as_ref()).await }
    });
    let Some(sm) = sm else {
        return;
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<HookEvent>();
    sm.usage_hook.install(Arc::new(LedgerHook(tx)));
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            let (spool, res) = match ev {
                HookEvent::Used {
                    spool,
                    before,
                    after,
                } => (spool, record_use(&pool, spool, before, after).await),
                HookEvent::Set {
                    spool,
                    before,
                    after,
                } => (spool, record_set(&pool, spool, before, after).await),
            };
            if let Err(e) = res {
                warn!(spool, "usage ledger: {e}");
                continue;
            }
            if let Err(e) = refresh_and_check(&pool, &sm, &bus, spool).await {
                debug!(spool, "refresh range: {e}");
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Verdict
// ---------------------------------------------------------------------------

/// Verdict for `need` grams on a spool with `range` left.
pub fn verdict(need: f64, range: &Range) -> Enough {
    enough(need, range)
}

// ---------------------------------------------------------------------------
// Prints started outside Foreman
// ---------------------------------------------------------------------------

/// A print Foreman did not send: the job is recorded and nothing is deducted. Ask the
/// owner which spool it used and roughly how much.
pub async fn ask_attribution(pool: &SqlitePool, bus: &broadcast::Sender<ServerEvent>, job: &Job) {
    let Some(printer_id) = job.printer_id else {
        return;
    };
    let kind = format!("{KIND_ATTRIBUTE}:{}", job.id);
    let title = format!(
        "{}: which spool did \"{}\" use, and roughly how much?",
        job.printer_name, job.file_name
    );
    raise(
        pool,
        bus,
        Some(printer_id),
        &kind,
        &title,
        None,
        Some(job.id),
    )
    .await;
}

/// The owner answered: deduct `grams` (a rough figure) from `spool` for `job`.
pub async fn attribute(
    pool: &SqlitePool,
    env: &dyn SchedEnv,
    bus: &broadcast::Sender<ServerEvent>,
    job_id: i64,
    spool_id: i64,
    grams: f64,
) -> Result<(), AppError> {
    if !grams.is_finite() || grams < 0.0 {
        return Err(AppError::InvalidInput("grams must be 0 or more".into()));
    }
    let job = repo::job::get(pool, job_id).await?;
    let s = load_settings(pool).await;
    // A rough figure from the owner: the progress error is the honest margin.
    let g = round2(grams);
    let range = Range {
        best: g,
        min: round2(g * (1.0 - s.progress_error)),
        max: round2(g * (1.0 + s.progress_error)),
    };
    let key = format!("job:{job_id}:attributed");
    let row = ledger::insert_once(
        pool,
        &key,
        Some(job_id),
        0,
        spool_id,
        LedgerKind::Measured,
        range,
        Some("named by the owner"),
    )
    .await?;
    if let Some(row) = row {
        apply_row(pool, env, &row).await;
        if let Err(e) = env.settle_spool_range(spool_id).await {
            debug!(spool_id, "refresh range: {e}");
        }
    }
    if let Some(printer_id) = job.printer_id {
        clear(
            pool,
            bus,
            Some(printer_id),
            &format!("{KIND_ATTRIBUTE}:{job_id}"),
        )
        .await;
    }
    Ok(())
}

pub async fn raise(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: Option<i64>,
    kind: &str,
    title: &str,
    body: Option<&str>,
    job_id: Option<i64>,
) {
    match repo::attention::raise(pool, printer_id, kind, title, body).await {
        Ok(None) => {}
        Ok(Some(r)) => {
            if let Some(j) = job_id {
                if let Err(e) = repo::attention::set_job(pool, r.item.id, j).await {
                    debug!(kind, "attention job link: {e}");
                }
            }
            let _ = bus.send(ServerEvent::attention_raised(
                r.created,
                AttentionItemEvent {
                    id: r.item.id,
                    printer_id,
                    kind: kind.to_owned(),
                    title: r.item.title,
                    body: r.item.body,
                },
            ));
        }
        Err(e) => warn!(kind, "raise attention: {e}"),
    }
}

pub async fn clear(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: Option<i64>,
    kind: &str,
) {
    match repo::attention::clear_open(pool, printer_id, kind).await {
        Ok(Some(id)) => {
            let _ = bus.send(ServerEvent::AttentionCleared {
                item_id: id,
                printer_id,
            });
        }
        Ok(None) => {}
        Err(e) => warn!(kind, "clear attention: {e}"),
    }
}
