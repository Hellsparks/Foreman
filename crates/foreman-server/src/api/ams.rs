//! Answering the AMS questions in Attention (docs/11 "identity").
//!
//! - `GET  /api/printers/{id}/ams/{slot}`         — what the slot reports now, and which
//!   spools could be in it
//! - `POST /api/printers/{id}/ams/{slot}/assign`  — `{spool_id}`: that one is
//! - `GET/PUT /api/printers/{id}/ams-write`     — also set the slot on the printer?
//!
//! Only Foreman's own records change unless that is on (`ams_write`).

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use foreman_core::{
    ams,
    domain::FirmwareKind,
    error::AppError,
    events::{AmsTray, TrayIdentity},
    filament::{ams_slot_label, SpoolFacts},
    repo,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ams_engine, ams_write,
    api::spools::{err, sm, ApiErr},
    auth::AuthCtx,
    spools,
    state::AppState,
};

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AmsQuestion {
    pub slot: u32,
    /// "AMS 1 · slot 2".
    pub label: String,
    /// What the printer says is in the slot.
    pub identity: TrayIdentity,
    pub tray: Option<AmsTray>,
    /// The spool assigned to the slot in Foreman.
    pub assigned: Option<SpoolFacts>,
    /// The one spool whose material and colour fit.
    pub suggestion: Option<SpoolFacts>,
    /// Spools of the slot's material that aren't in another slot (every one of them
    /// when the printer has no material for it).
    pub spools: Vec<SpoolFacts>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct AssignAmsSpool {
    #[ts(type = "number")]
    pub spool_id: i64,
    /// The owner confirmed writing this spool over a slot that says otherwise.
    #[serde(default)]
    #[ts(optional)]
    pub confirm_write: Option<bool>,
}

async fn live(
    state: &AppState,
    printer_id: i64,
    slot: u32,
) -> Result<(TrayIdentity, Option<AmsTray>), ApiErr> {
    let status = state.driver_manager.get_status(printer_id).await;
    let found = status.and_then(|s| {
        let identity = s.tray_identity.iter().find(|i| i.slot == slot)?.clone();
        let tray = s.ams_trays.iter().find(|t| t.slot == slot).cloned();
        (identity.identity != "empty").then_some((identity, tray))
    });
    found.ok_or_else(|| {
        err(AppError::NotFound(format!(
            "the printer reports nothing in {}",
            ams_slot_label(slot)
        )))
    })
}

/// Whether assigning a spool also sets the slot on the printer.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AmsWrite {
    /// The printer has AMS slots to set (Bambu).
    pub supported: bool,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SetAmsWrite {
    pub enabled: bool,
    /// Switch off again after one send (a live test).
    #[serde(default)]
    #[ts(optional)]
    pub once: Option<bool>,
}

async fn write_state(state: &AppState, id: i64) -> Result<Json<AmsWrite>, ApiErr> {
    let pool = &state.foreman_db.pool;
    let printer = repo::printer::get(pool, id).await.map_err(err)?;
    Ok(Json(AmsWrite {
        supported: printer.firmware == FirmwareKind::Bambu,
        enabled: ams_write::enabled(pool, id).await.map_err(err)?,
    }))
}

/// `GET /api/printers/{id}/ams-write`.
pub async fn get_write(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<AmsWrite>, ApiErr> {
    write_state(&state, id).await
}

/// `PUT /api/printers/{id}/ams-write`. Nothing is sent by switching it on.
pub async fn set_write(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(req): Json<SetAmsWrite>,
) -> Result<Json<AmsWrite>, ApiErr> {
    let pool = &state.foreman_db.pool;
    let printer = repo::printer::get(pool, id).await.map_err(err)?;
    let once = req.once.unwrap_or(false);
    ams_write::set_enabled(pool, id, req.enabled, once)
        .await
        .map_err(err)?;
    let line = format!(
        "ams.write {} {}",
        printer.name,
        if req.enabled { "on" } else { "off" }
    );
    if let Err(e) = repo::audit_log::insert(pool, Some(id), Some(&ctx.username), &line).await {
        tracing::warn!(printer_id = id, "audit_log insert failed: {e}");
    }
    write_state(&state, id).await
}

/// `GET /api/printers/{id}/ams/{slot}`.
pub async fn question(
    State(state): State<AppState>,
    Path((id, slot)): Path<(i64, u32)>,
) -> Result<Json<AmsQuestion>, ApiErr> {
    let sm = sm(&state)?;
    let (identity, tray) = live(&state, id, slot).await?;
    let pool = &state.foreman_db.pool;
    let assignments = repo::printer_spool::all(pool).await.map_err(err)?;
    let assigned = match assignments.iter().find(|(p, t, _)| (*p, *t) == (id, slot)) {
        Some((_, _, s)) => Some(spools::spool(sm, *s).await.map_err(err)?),
        None => None,
    };
    let taken: Vec<i64> = assignments
        .into_iter()
        .filter(|(p, t, _)| (*p, *t) != (id, slot))
        .map(|(_, _, s)| s)
        .collect();
    let all = spools::all(sm, false).await.map_err(err)?;
    let material = tray.as_ref().and_then(|t| t.material.as_deref());
    let colour = tray.as_ref().and_then(|t| t.color.as_deref());
    let close = ams::candidates(&all, material, colour, &taken);
    let suggestion = match close.as_slice() {
        [one] if identity.tray_uuid.is_none() => Some((*one).clone()),
        _ => None,
    };
    let offered = all
        .iter()
        .filter(|s| !taken.contains(&s.id))
        .filter(|s| material.is_none_or(|m| ams::material_fits(s, m)))
        .cloned()
        .collect();
    Ok(Json(AmsQuestion {
        slot,
        label: ams_slot_label(slot),
        identity,
        tray,
        assigned,
        suggestion,
        spools: offered,
    }))
}

/// `POST /api/printers/{id}/ams/{slot}/assign`.
pub async fn assign(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path((id, slot)): Path<(i64, u32)>,
    Json(req): Json<AssignAmsSpool>,
) -> Result<Json<SpoolFacts>, ApiErr> {
    let sm = sm(&state)?;
    let pool = &state.foreman_db.pool;
    let printer = repo::printer::get(pool, id).await.map_err(err)?;
    let spool = spools::spool(sm, req.spool_id).await.map_err(err)?;
    let (identity, _) = live(&state, id, slot).await?;
    if req.confirm_write != Some(true) {
        if let Some(question) = ams_write::confirmation(&state, &printer, slot, &spool, &[]).await {
            return Err(crate::api::spools::confirm_write(question));
        }
    }
    // The tag goes on the record first: from now on this spool is known on sight.
    if let Some(uuid) = identity.tray_uuid.as_deref() {
        spools::set_tray_uuid(sm, spool.id, uuid)
            .await
            .map_err(err)?;
    }
    let engine = ams_engine::Ctx {
        pool,
        sm,
        bus: &state.bus_tx,
    };
    ams_engine::move_spool(&engine, id, slot, spool.id)
        .await
        .map_err(err)?;
    ams_engine::clear_questions(pool, &state.bus_tx, id, slot).await;
    ams_write::write_slot(&state, &printer, slot, &spool, Some(&ctx.username)).await;
    let line = format!(
        "spool.assign {} → {} {}",
        spool.label(),
        printer.name,
        ams_slot_label(slot)
    );
    if let Err(e) = repo::audit_log::insert(pool, Some(id), Some(&ctx.username), &line).await {
        tracing::warn!(printer_id = id, "audit_log insert failed: {e}");
    }
    spools::spool(sm, spool.id).await.map(Json).map_err(err)
}
