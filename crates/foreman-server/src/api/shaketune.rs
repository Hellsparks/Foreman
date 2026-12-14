//! Shake&Tune history (doc 15):
//! - `GET  /api/shaketune/overview` — printers with Shake&Tune, tags, raw retention
//! - `PUT  /api/shaketune/settings` — `{keep_raw_runs}`
//! - `GET  /api/shaketune/runs?printer=&kind=`
//! - `GET  /api/shaketune/runs/{id}` (+ `/png`, `/raw`)
//! - `PATCH /api/shaketune/runs/{id}` — `{note?, tags?, baseline?}`
//! - `POST /api/shaketune/runs/{id}/recompute`
//! - `POST /api/printers/{id}/shaketune/scan` — copy new results now
//! - `GET  /api/shaketune/compare?ids=1,2` — curves of 2 to 8 runs of one test
//! - `GET  /api/shaketune/trends?printer=` — its runs and services over time

use axum::{
    extract::{Path, Query, State},
    http::header,
    response::IntoResponse,
    Extension, Json,
};
use foreman_core::{
    error::AppError,
    repo::{self, shaketune::Run},
    shaketune::{Curves, Kind},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ssh::{ApiError, ApiResult};
use crate::{
    auth::AuthCtx,
    shaketune::{self as svc, ScanReport},
    state::AppState,
};

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTunePrinter")]
pub struct Printer {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    /// Connected and reporting a `[shaketune]` section.
    pub installed: bool,
    /// Only known while installed.
    pub keep_raw_data: Option<bool>,
}

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTuneOverview")]
pub struct Overview {
    /// Klipper printers that have Shake&Tune or stored runs.
    pub printers: Vec<Printer>,
    pub tags: Vec<String>,
    pub keep_raw_runs: u32,
}

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTuneRunDetail")]
pub struct RunDetail {
    pub run: Run,
    pub curves: Option<Curves>,
    /// Services marked done since the run before it of the same kind.
    pub maintenance_since_previous: Vec<String>,
}

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTuneCompared")]
pub struct Compared {
    pub run: Run,
    pub curves: Curves,
}

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTuneService")]
pub struct Service {
    pub done_at: String,
    pub task_name: String,
}

#[derive(Serialize, TS)]
#[ts(export, rename = "ShakeTuneTrends")]
pub struct Trends {
    /// Oldest first.
    pub runs: Vec<Run>,
    pub services: Vec<Service>,
}

#[derive(Deserialize)]
pub struct CompareQuery {
    /// Comma-separated run ids.
    pub ids: String,
}

#[derive(Deserialize)]
pub struct TrendsQuery {
    pub printer: i64,
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub printer: Option<i64>,
    pub kind: Option<String>,
}

#[derive(Deserialize, Serialize, TS)]
#[ts(export, rename = "ShakeTunePatch")]
pub struct Patch {
    #[ts(optional)]
    pub note: Option<String>,
    #[ts(optional)]
    pub tags: Option<Vec<String>>,
    #[ts(optional)]
    pub baseline: Option<bool>,
}

#[derive(Deserialize, Serialize, TS)]
#[ts(export, rename = "ShakeTuneSettings")]
pub struct Settings {
    pub keep_raw_runs: u32,
}

pub async fn overview(State(state): State<AppState>) -> ApiResult<Json<Overview>> {
    let pool = &state.foreman_db.pool;
    let runs = repo::shaketune::list(pool, None, None).await?;
    let mut printers = Vec::new();
    for p in repo::printer::list(pool).await? {
        let caps = state
            .driver_manager
            .get_capabilities(p.id)
            .await
            .and_then(|c| c.shaketune);
        if caps.is_some() || runs.iter().any(|r| r.printer_id == p.id) {
            printers.push(Printer {
                id: p.id,
                name: p.name,
                installed: caps.is_some(),
                keep_raw_data: caps.map(|c| c.keep_raw_data),
            });
        }
    }
    Ok(Json(Overview {
        printers,
        tags: repo::shaketune::all_tags(pool).await?,
        keep_raw_runs: svc::keep_raw_runs(&state).await?,
    }))
}

pub async fn settings(
    State(state): State<AppState>,
    Json(s): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    svc::set_keep_raw_runs(&state, s.keep_raw_runs).await?;
    Ok(Json(s))
}

pub async fn runs(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<Run>>> {
    let kind = match q.kind.as_deref().filter(|k| !k.is_empty()) {
        Some(k) => Some(
            Kind::parse(k).ok_or_else(|| AppError::InvalidInput(format!("unknown kind {k}")))?,
        ),
        None => None,
    };
    Ok(Json(
        repo::shaketune::list(&state.foreman_db.pool, q.printer, kind).await?,
    ))
}

async fn detail(state: &AppState, id: i64) -> Result<RunDetail, AppError> {
    let pool = &state.foreman_db.pool;
    let run = repo::shaketune::get(pool, id).await?;
    let previous = repo::shaketune::list(pool, Some(run.printer_id), Some(run.kind))
        .await?
        .into_iter()
        .find(|r| r.ran_at < run.ran_at);
    let maintenance_since_previous = match previous {
        Some(prev) => repo::maintenance::history(pool, None, Some(run.printer_id))
            .await?
            .into_iter()
            .filter(|log| {
                log.done_at
                    .parse::<chrono::DateTime<chrono::Utc>>()
                    .is_ok_and(|done| done > prev.ran_at && done <= run.ran_at)
            })
            .map(|log| log.task_name)
            .collect(),
        None => Vec::new(),
    };
    Ok(RunDetail {
        curves: repo::shaketune::curves(pool, id).await?,
        run,
        maintenance_since_previous,
    })
}

pub async fn run(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<RunDetail>> {
    Ok(Json(detail(&state, id).await?))
}

pub async fn update(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(patch): Json<Patch>,
) -> ApiResult<Json<RunDetail>> {
    let pool = &state.foreman_db.pool;
    repo::shaketune::get(pool, id).await?;
    if let Some(note) = &patch.note {
        repo::shaketune::set_note(pool, id, note, &ctx.username).await?;
    }
    if let Some(tags) = &patch.tags {
        repo::shaketune::set_tags(pool, id, tags).await?;
    }
    if let Some(baseline) = patch.baseline {
        repo::shaketune::set_baseline(pool, id, baseline).await?;
    }
    Ok(Json(detail(&state, id).await?))
}

async fn file(state: &AppState, rel: Option<String>) -> Result<(String, Vec<u8>), ApiError> {
    let rel = rel.ok_or_else(|| AppError::NotFound("file not stored".into()))?;
    let data = tokio::fs::read(state.data_dir.join(&rel))
        .await
        .map_err(|e| AppError::NotFound(format!("stored file: {e}")))?;
    let name = rel.rsplit('/').next().unwrap_or("run").to_owned();
    Ok((name, data))
}

pub async fn png(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<impl IntoResponse> {
    let (png, _) = repo::shaketune::paths(&state.foreman_db.pool, id).await?;
    let (_, data) = file(&state, png).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], data))
}

pub async fn raw(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<impl IntoResponse> {
    let (_, raw) = repo::shaketune::paths(&state.foreman_db.pool, id).await?;
    let (name, data) = file(&state, raw).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        data,
    ))
}

pub async fn recompute(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<RunDetail>> {
    svc::recompute(&state, id).await?;
    Ok(Json(detail(&state, id).await?))
}

/// The most runs one chart can still tell apart.
const MAX_COMPARED: usize = 8;

pub async fn compare(
    State(state): State<AppState>,
    Query(q): Query<CompareQuery>,
) -> ApiResult<Json<Vec<Compared>>> {
    let invalid = |m: &str| AppError::InvalidInput(m.to_owned());
    let ids: Vec<i64> = q
        .ids
        .split(',')
        .map(|s| s.trim().parse())
        .collect::<Result<_, _>>()
        .map_err(|_| invalid("ids must be numbers"))?;
    if ids.len() < 2 || ids.len() > MAX_COMPARED {
        return Err(invalid("pick 2 to 8 runs").into());
    }
    let pool = &state.foreman_db.pool;
    let mut out: Vec<Compared> = Vec::with_capacity(ids.len());
    for id in ids {
        let run = repo::shaketune::get(pool, id).await?;
        if out.first().is_some_and(|c| c.run.kind != run.kind) {
            return Err(invalid("only runs of the same test can be compared").into());
        }
        let curves = repo::shaketune::curves(pool, id)
            .await?
            .ok_or_else(|| invalid("a picked run has no curves"))?;
        out.push(Compared { run, curves });
    }
    Ok(Json(out))
}

pub async fn trends(
    State(state): State<AppState>,
    Query(q): Query<TrendsQuery>,
) -> ApiResult<Json<Trends>> {
    let pool = &state.foreman_db.pool;
    let mut runs = repo::shaketune::list(pool, Some(q.printer), None).await?;
    runs.reverse();
    let services = repo::maintenance::history(pool, None, Some(q.printer))
        .await?
        .into_iter()
        .map(|log| Service {
            done_at: log.done_at,
            task_name: log.task_name,
        })
        .collect();
    Ok(Json(Trends { runs, services }))
}

pub async fn scan(
    State(state): State<AppState>,
    Path(printer_id): Path<i64>,
) -> ApiResult<Json<ScanReport>> {
    Ok(Json(svc::scan(&state, printer_id).await?))
}
