//! Keeps Foreman's slot assignments in step with what the AMS reports (docs/11
//! "identity"). The last state per printer is stored, so a restart neither repeats a
//! question nor misses a swap. It only writes Foreman's own `printer_spool` table and
//! Attention items: nothing is sent to a printer from here (see `ams_write`).

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use foreman_core::{
    ams::{self, Change, Slot, Slots},
    error::AppError,
    events::{PrinterState, PrinterStatus, ServerEvent},
    filament::ams_slot_label,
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
/// A spool was assigned but the printer could not be told (not a question).
pub const KIND_WRITE: &str = "ams_write";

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
    if after != before {
        act(ctx, printer_id, &before, &now).await?;
        let raw = serde_json::to_string(&after).map_err(|e| AppError::Internal(e.to_string()))?;
        repo::setting::set(ctx.pool, &setting_key(printer_id), &raw).await?;
    }
    seen.insert(printer_id, after);
    check_remaining(ctx, printer_id, status).await
}

async fn act(ctx: &Ctx<'_>, printer_id: i64, before: &Slots, now: &Slots) -> Result<(), AppError> {
    for (slot, change) in ams::diff(before, now) {
        let Some(cur) = now.get(&slot) else {
            continue;
        };
        info!(printer_id, slot, ?change, material = ?cur.material, color = ?cur.color, "AMS slot");
        apply(ctx, printer_id, slot, before.get(&slot), cur, change).await?;
    }
    Ok(())
}

/// Which spool each slot was already asked about: a dismissed question stays dismissed
/// until the amounts agree again, or another spool is in the slot.
async fn asked_remain(pool: &SqlitePool, printer_id: i64) -> Result<BTreeMap<u32, i64>, AppError> {
    let raw = repo::setting::get(pool, &format!("ams.remain.{printer_id}")).await?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default())
}

/// The AMS says how full an RFID spool is, to about a percent: ask when Foreman's
/// range for that spool doesn't reach it. Not while printing (both are moving), and
/// nothing is changed without the owner.
async fn check_remaining(
    ctx: &Ctx<'_>,
    printer_id: i64,
    status: &PrinterStatus,
) -> Result<(), AppError> {
    if matches!(
        status.state,
        PrinterState::Printing | PrinterState::Paused | PrinterState::Offline
    ) {
        return Ok(());
    }
    let read: Vec<(u32, f64, f64)> = status
        .ams_trays
        .iter()
        .filter_map(|t| {
            let weight = status
                .tray_identity
                .iter()
                .find(|i| i.slot == t.slot)?
                .weight_g?;
            Some((t.slot, f64::from(t.remaining?), f64::from(weight)))
        })
        .collect();
    if read.is_empty() {
        return Ok(());
    }
    let before = asked_remain(ctx.pool, printer_id).await?;
    let mut asked = before.clone();
    for (slot, percent, weight) in read {
        let Some(id) = assigned(ctx, printer_id, slot).await? else {
            continue;
        };
        let spool = spools::spool(ctx.sm, id).await?;
        let Some(left) = spool.left() else {
            continue;
        };
        let lowest = (percent - 1.0).max(0.0) / 100.0 * weight;
        let highest = (percent + 1.0).min(100.0) / 100.0 * weight;
        let kind = format!("{KIND_REMAIN}:{slot}");
        if lowest <= left.max && highest >= left.min {
            asked.remove(&slot);
            usage_engine::clear(ctx.pool, ctx.bus, Some(printer_id), &kind).await;
        } else if asked.get(&slot) != Some(&id) {
            asked.insert(slot, id);
            let question = format!(
                "{} says {percent:.0} % ({:.0} g) is left of {}, Foreman has {:.0} g",
                ams_slot_label(slot),
                percent / 100.0 * weight,
                spool.label(),
                left.best
            );
            ask(ctx, printer_id, slot, KIND_REMAIN, &question).await?;
        }
    }
    if asked != before {
        let raw = serde_json::to_string(&asked).map_err(|e| AppError::Internal(e.to_string()))?;
        repo::setting::set(ctx.pool, &format!("ams.remain.{printer_id}"), &raw).await?;
    }
    Ok(())
}

async fn assigned(ctx: &Ctx<'_>, printer_id: i64, slot: u32) -> Result<Option<i64>, AppError> {
    Ok(repo::printer_spool::list(ctx.pool, printer_id)
        .await?
        .into_iter()
        .find(|(t, _)| *t == slot)
        .map(|(_, s)| s))
}

/// The spools Foreman put on a printer's slots by itself and nobody has confirmed, by
/// slot. A mark counts only while that spool is still the one assigned.
pub async fn assumed(pool: &SqlitePool, printer_id: i64) -> Result<BTreeMap<u32, i64>, AppError> {
    let raw = repo::setting::get(pool, &format!("ams.assumed.{printer_id}")).await?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default())
}

/// Mark a slot's spool as assumed, or (`None`) as the owner's own choice.
pub async fn set_assumed(
    pool: &SqlitePool,
    printer_id: i64,
    slot: u32,
    spool_id: Option<i64>,
) -> Result<(), AppError> {
    let mut marks = assumed(pool, printer_id).await?;
    let changed = match spool_id {
        Some(id) => marks.insert(slot, id) != Some(id),
        None => marks.remove(&slot).is_some(),
    };
    if changed {
        let raw = serde_json::to_string(&marks).map_err(|e| AppError::Internal(e.to_string()))?;
        repo::setting::set(pool, &format!("ams.assumed.{printer_id}"), &raw).await?;
    }
    Ok(())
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

/// Put a spool in a slot and take it out of any other it was assigned to (a physical
/// spool is in one place). Klipper's own active spool is never touched.
pub async fn move_spool(
    ctx: &Ctx<'_>,
    printer_id: i64,
    slot: u32,
    spool_id: i64,
) -> Result<(), AppError> {
    for (p, t) in repo::printer_spool::holding(ctx.pool, spool_id).await? {
        if (p, t) != (printer_id, slot) {
            assign(ctx, p, t, None).await?;
        }
    }
    assign(ctx, printer_id, slot, Some(spool_id)).await
}

/// Raise the question `kind` about a slot.
async fn ask(
    ctx: &Ctx<'_>,
    printer_id: i64,
    slot: u32,
    kind: &str,
    question: &str,
) -> Result<(), AppError> {
    let printer = repo::printer::get(ctx.pool, printer_id).await?;
    let title = format!("{}: {question}", printer.name);
    usage_engine::raise(
        ctx.pool,
        ctx.bus,
        Some(printer_id),
        &format!("{kind}:{slot}"),
        &title,
        None,
        None,
    )
    .await;
    Ok(())
}

/// Drop every open question about a slot (it has been answered, or no longer applies).
pub async fn clear_questions(
    pool: &SqlitePool,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    slot: u32,
) {
    for kind in [
        KIND_NEW_SPOOL,
        KIND_CONFIRM,
        KIND_WHICH,
        KIND_REMAIN,
        KIND_WRITE,
    ] {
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
    // A tag Foreman knows names the spool, whatever was assigned before.
    if let Some(uuid) = cur.tray_uuid.as_deref() {
        let known = spools::all(ctx.sm, true)
            .await?
            .into_iter()
            .find(|s| s.tray_uuid.as_deref() == Some(uuid));
        if let Some(s) = known {
            return move_spool(ctx, printer_id, slot, s.id).await;
        }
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
    let place = ams_slot_label(slot);
    if cur.tray_uuid.is_some() {
        let question = format!("new Bambu spool in {place}");
        return ask(ctx, printer_id, slot, KIND_NEW_SPOOL, &question).await;
    }
    // No tag: the one spool that fits goes on the slot, marked as assumed. The printer
    // is not written: nobody picked this spool.
    let spools = spools::all(ctx.sm, false).await?;
    let taken: Vec<i64> = repo::printer_spool::all(ctx.pool)
        .await?
        .into_iter()
        .filter(|(p, t, _)| (*p, *t) != (printer_id, slot))
        .map(|(_, _, s)| s)
        .collect();
    let material = cur.material.as_deref();
    match ams::candidates(&spools, material, cur.color.as_deref(), &taken).as_slice() {
        [one] => {
            set_assumed(ctx.pool, printer_id, slot, Some(one.id)).await?;
            assign(ctx, printer_id, slot, Some(one.id)).await
        }
        _ => {
            let what = material.map(|m| format!("{m} ")).unwrap_or_default();
            let question = format!("which {what}spool is in {place}?");
            ask(ctx, printer_id, slot, KIND_WHICH, &question).await
        }
    }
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
