//! Filament usage (doc 11): error margins, reweigh, which-spool answers, history.
//!
//! - `GET/PUT /api/settings/usage`        — error defaults and the reweigh thresholds
//! - `POST /api/spools/{id}/reweigh`      — `{remaining_weight}`: the owner weighed it
//! - `GET  /api/spools/{id}/usage`        — the spool's ledger, newest first
//! - `POST /api/jobs/{id}/attribute`      — `{spool_id, grams}`: which spool a print
//!   started outside Foreman used, and roughly how much

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use foreman_core::{
    repo::usage_ledger,
    usage::{Range, UsageSettings},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::spools::{err, sm, ApiErr};
use crate::{scheduler::LiveEnv, spools, state::AppState, usage_engine};

/// `GET /api/settings/usage`.
pub async fn get_settings(State(s): State<AppState>) -> Json<UsageSettings> {
    Json(usage_engine::load_settings(&s.foreman_db.pool).await)
}

/// `PUT /api/settings/usage`. Values out of range fall back to the defaults.
pub async fn put_settings(
    State(s): State<AppState>,
    Json(b): Json<UsageSettings>,
) -> Result<Json<UsageSettings>, ApiErr> {
    usage_engine::save_settings(&s.foreman_db.pool, &b)
        .await
        .map(Json)
        .map_err(err)
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct ReweighRequest {
    /// What the spool weighs now, filament only (grams).
    pub remaining_weight: f64,
}

/// `POST /api/spools/{id}/reweigh`: the spool holds `remaining_weight` g. The ledger gets
/// a reweigh row and the spool's range starts again at 0.
pub async fn reweigh(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<ReweighRequest>,
) -> Result<Json<Range>, ApiErr> {
    let sm = sm(&s)?;
    let pool = &s.foreman_db.pool;
    let range = usage_engine::reweigh(pool, sm, id, req.remaining_weight)
        .await
        .map_err(err)?;
    let label = spools::spool(sm, id)
        .await
        .map(|f| f.name)
        .unwrap_or_else(|_| format!("Spool #{id}"));
    usage_engine::check_wide(pool, &s.bus_tx, id, &label, &range).await;
    Ok(Json(range))
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct UsageEntry {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number | null")]
    pub job_id: Option<i64>,
    /// live | reconcile | stop | measured | reweigh.
    pub kind: String,
    /// Grams used (a reweigh: the correction it made).
    pub grams: Range,
    pub note: Option<String>,
}

/// `GET /api/spools/{id}/usage`.
pub async fn spool_usage(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<UsageEntry>>, ApiErr> {
    let rows = usage_ledger::for_spool(&s.foreman_db.pool, id, 100)
        .await
        .map_err(err)?;
    Ok(Json(
        rows.into_iter()
            .map(|r| UsageEntry {
                id: r.id,
                job_id: r.job_id,
                kind: r.kind.as_str().to_owned(),
                grams: r.range,
                note: r.note,
            })
            .collect(),
    ))
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct AttributeRequest {
    #[ts(type = "number")]
    pub spool_id: i64,
    /// Roughly how much it used, g.
    pub grams: f64,
}

/// `POST /api/jobs/{id}/attribute`.
pub async fn attribute(
    State(s): State<AppState>,
    Path(job_id): Path<i64>,
    Json(req): Json<AttributeRequest>,
) -> Result<StatusCode, ApiErr> {
    sm(&s)?;
    let env = LiveEnv {
        pool: s.foreman_db.pool.clone(),
        drivers: s.driver_manager.clone(),
        library: std::sync::Arc::clone(&s.library),
        tracking: std::sync::Arc::clone(&s.tracking),
        sent_slots: Default::default(),
        untracked: Default::default(),
    };
    usage_engine::attribute(
        &s.foreman_db.pool,
        &env,
        &s.bus_tx,
        job_id,
        req.spool_id,
        req.grams,
    )
    .await
    .map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}
