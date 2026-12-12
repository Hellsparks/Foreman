//! Keeps Foreman's slot assignments in step with what the AMS reports (docs/11
//! "identity"). The last state per printer is stored, so a restart neither repeats a
//! question nor misses a swap. It only writes Foreman's own `printer_spool` table and
//! Attention items: nothing is ever sent to a printer.

use std::{collections::HashMap, sync::Arc};

use foreman_core::{
    ams::{self, Change, Slot, Slots},
    error::AppError,
    events::{PrinterStatus, ServerEvent},
    repo,
};
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

use crate::{
    spools::{self, Spoolman},
    tracking::Tracking,
    usage_engine,
};

/// Attention kinds, each followed by `:<slot>`.
pub const KIND_NEW_SPOOL: &str = "ams_new_spool";
pub const KIND_CONFIRM: &str = "ams_confirm";
pub const KIND_WHICH: &str = "ams_which";
pub const KIND_REMAIN: &str = "ams_remain";

fn setting_key(printer_id: i64) -> String {
    format!("ams.slots.{printer_id}")
}

pub struct Ctx<'a> {
    pub pool: &'a SqlitePool,
    pub sm: &'a Spoolman,
    pub bus: &'a broadcast::Sender<ServerEvent>,
}

/// The slots of each printer as last seen (a copy of the stored setting).
pub type Seen = HashMap<i64, Slots>;

async fn load(pool: &SqlitePool, printer_id: i64) -> Result<Slots, AppError> {
    let raw = repo::setting::get(pool, &setting_key(printer_id)).await?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default())
}

/// Take in one status report: act on every slot that differs from what was last seen.
pub async fn observe(
    ctx: &Ctx<'_>,
    seen: &mut Seen,
    printer_id: i64,
    status: &PrinterStatus,
) -> Result<(), AppError> {
    let now = ams::slots_of(status);
    if now.is_empty() {
        return Ok(());
    }
    let before = match seen.get(&printer_id) {
        Some(s) => s.clone(),
        None => load(ctx.pool, printer_id).await?,
    };
    let mut after = before.clone();
    after.extend(now.clone());
    if after == before {
        seen.insert(printer_id, after);
        return Ok(());
    }
    for (slot, change) in ams::diff(&before, &now) {
        let Some(cur) = now.get(&slot) else {
            continue;
        };
        info!(printer_id, slot, ?change, material = ?cur.material, color = ?cur.color, "AMS slot");
        apply(ctx, printer_id, slot, before.get(&slot), cur, change).await?;
    }
    let raw = serde_json::to_string(&after).map_err(|e| AppError::Internal(e.to_string()))?;
    repo::setting::set(ctx.pool, &setting_key(printer_id), &raw).await?;
    seen.insert(printer_id, after);
    Ok(())
}

async fn assigned(ctx: &Ctx<'_>, printer_id: i64, slot: u32) -> Result<Option<i64>, AppError> {
    Ok(repo::printer_spool::list(ctx.pool, printer_id)
        .await?
        .into_iter()
        .find(|(t, _)| *t == slot)
        .map(|(_, s)| s))
}

/// Set a slot's spool in Foreman and tell clients to refetch.
async fn assign(
    ctx: &Ctx<'_>,
    printer_id: i64,
    slot: u32,
    spool_id: Option<i64>,
) -> Result<(), AppError> {
    repo::printer_spool::set(ctx.pool, printer_id, slot, spool_id).await?;
    let _ = ctx.bus.send(ServerEvent::SpoolLoaded {
        printer_id,
        tool: slot,
        spool_id,
    });
    Ok(())
}

/// Drop every open question about a slot (it has been answered, or no longer applies).
pub async fn clear_questions(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    slot: u32,
) {
    for kind in [KIND_NEW_SPOOL, KIND_CONFIRM, KIND_WHICH, KIND_REMAIN] {
        usage_engine::clear(pool, bus, Some(printer_id), &format!("{kind}:{slot}")).await;
    }
}

async fn apply(
    ctx: &Ctx<'_>,
    printer_id: i64,
    slot: u32,
    before: Option<&Slot>,
    cur: &Slot,
    change: Change,
) -> Result<(), AppError> {
    let held = assigned(ctx, printer_id, slot).await?;
    clear_questions(ctx.pool, ctx.bus, printer_id, slot).await;
    if change == Change::Removed {
        if held.is_some() {
            assign(ctx, printer_id, slot, None).await?;
        }
        return Ok(());
    }
    if let Some(id) = held {
        // Another tag is another spool, whatever its colour.
        let same_tag = before.is_none_or(|b| b.tray_uuid == cur.tray_uuid);
        let fits = match spools::spool(ctx.sm, id).await {
            Ok(s) => ams::still_fits(&s, cur),
            Err(e) => {
                debug!(spool = id, "assigned spool: {e}");
                false
            }
        };
        // A slot seen for the first time keeps what the owner assigned.
        if before.is_none() || (same_tag && fits) {
            return Ok(());
        }
        assign(ctx, printer_id, slot, None).await?;
    }
    Ok(())
}

/// Listen to the printers' status reports.
pub fn start(pool: SqlitePool, tracking: Arc<Tracking>, bus: Arc<broadcast::Sender<ServerEvent>>) {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        let mut seen = Seen::new();
        loop {
            let (printer_id, status) = match rx.recv().await {
                Ok(ServerEvent::PrinterStatus { printer_id, status }) => (printer_id, status),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            };
            if status.tray_identity.is_empty() {
                continue;
            }
            // Off (or Spoolman down): the stored state waits, so a swap is still seen.
            let Some(sm) = tracking.spools() else {
                continue;
            };
            let ctx = Ctx {
                pool: &pool,
                sm,
                bus: &bus,
            };
            if let Err(e) = observe(&ctx, &mut seen, printer_id, &status).await {
                warn!(printer_id, "AMS slots: {e}");
            }
        }
    });
}
