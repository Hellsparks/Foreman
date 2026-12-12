//! Telling the printer what the owner picked: after a spool is assigned to an AMS slot
//! in Foreman, the slot is set to that material and colour (`ams_filament_setting`), so
//! it is entered once. Happens whenever the printer allows control over LAN (there is
//! no switch); never for a spool the AMS read by RFID. During a print the write waits
//! for the print to end. A spool that doesn't match what the slot reports is only
//! written after the owner confirmed the exact change.

use std::collections::BTreeMap;

use foreman_core::{
    ams,
    domain::{FirmwareKind, Printer},
    driver::AmsSlotSetting,
    drivers::bambu_control::{lan_control, EXTERNAL_SLOT},
    error::AppError,
    events::{PrinterState, PrinterStatus, ServerEvent},
    filament::{ams_slot_label, GuardCode, GuardWarning, PrinterWrite, SlotWrite, SpoolFacts},
    repo,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tracing::warn;

use crate::{ams_engine, state::AppState, usage_engine};

/// A write waiting for the print to end. It only goes out if the slot and Foreman's
/// assignment are still what they were when it was queued.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Queued {
    spool_id: Option<i64>,
    tray_material: Option<String>,
    tray_color: Option<String>,
    tray_info_idx: String,
    tray_type: String,
    color: String,
    nozzle_temp_min: u32,
    nozzle_temp_max: u32,
}

impl Queued {
    fn setting(&self, slot: u32) -> AmsSlotSetting {
        AmsSlotSetting {
            slot,
            tray_info_idx: self.tray_info_idx.clone(),
            tray_type: self.tray_type.clone(),
            color: self.color.clone(),
            nozzle_temp_min: self.nozzle_temp_min,
            nozzle_temp_max: self.nozzle_temp_max,
        }
    }
}

fn queue_key(printer_id: i64) -> String {
    format!("ams.queued.{printer_id}")
}

async fn queue(pool: &SqlitePool, printer_id: i64) -> Result<BTreeMap<u32, Queued>, AppError> {
    let raw = repo::setting::get(pool, &queue_key(printer_id)).await?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default())
}

async fn save_queue(
    pool: &SqlitePool,
    printer_id: i64,
    queued: &BTreeMap<u32, Queued>,
) -> Result<(), AppError> {
    let raw = serde_json::to_string(queued).map_err(|e| AppError::Internal(e.to_string()))?;
    repo::setting::set(pool, &queue_key(printer_id), &raw).await
}

/// The slots of a printer with a write waiting.
pub async fn queued_slots(pool: &SqlitePool, printer_id: i64) -> Vec<u32> {
    queue(pool, printer_id)
        .await
        .map(|q| q.into_keys().collect())
        .unwrap_or_default()
}

/// Forget a waiting write: the slot's assignment has changed.
pub async fn drop_queued(pool: &SqlitePool, printer_id: i64, slot: u32) {
    let Ok(mut queued) = queue(pool, printer_id).await else {
        return;
    };
    if queued.remove(&slot).is_some() {
        if let Err(e) = save_queue(pool, printer_id, &queued).await {
            warn!(printer_id, "queued AMS write: {e}");
        }
    }
}

/// Whether `printer` lets its AMS slots be set at all. A watch-only printer is left
/// alone without a word: there is nothing the owner could do from here.
fn can_write(printer: &Printer) -> bool {
    printer.firmware == FirmwareKind::Bambu
        && lan_control(
            printer.serial_number.as_deref(),
            printer.bambu_firmware.as_deref(),
            printer.lan_developer_mode,
        )
        .is_ok()
}

fn busy(state: &PrinterState) -> bool {
    matches!(state, PrinterState::Printing | PrinterState::Paused)
}

/// Whether the slot is one that may be written: loaded, and not holding a Bambu tag
/// (the AMS knows that spool better than Foreman does).
fn tagged(status: &PrinterStatus, slot: u32) -> Option<bool> {
    let identity = status.tray_identity.iter().find(|i| i.slot == slot)?;
    (identity.identity != "empty")
        .then(|| identity.identity == "rfid" || identity.tray_uuid.is_some())
}

/// What the slot card says an assignment will do on the printer.
pub fn slot_write(
    printer: &Printer,
    status: Option<&PrinterStatus>,
    slot: u32,
    queued: bool,
) -> Option<SlotWrite> {
    // The external holder is never written: nothing tells whether it holds anything.
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return None;
    }
    if queued {
        return Some(SlotWrite::Queued);
    }
    let status = status.filter(|s| s.state != PrinterState::Offline)?;
    Some(match tagged(status, slot)? {
        true => SlotWrite::Rfid,
        false if busy(&status.state) => SlotWrite::AfterPrint,
        false => SlotWrite::Now,
    })
}

/// What assigning `spool` to `slot` would send, and whether it has to wait.
/// `Ok(None)` = nothing to write, `Err` = there is something to write but it can't be.
async fn planned(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    spool: &SpoolFacts,
) -> Result<Option<(AmsSlotSetting, bool)>, String> {
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return Ok(None);
    }
    let Some(status) = state.driver_manager.get_status(printer.id).await else {
        return Err("the printer has not reported yet".into());
    };
    if tagged(&status, slot) != Some(false) {
        return Ok(None);
    }
    let setting = ams::slot_setting(spool, slot)?;
    // What the slot already says stays: it may name a better preset than a generic one.
    let same = status.ams_trays.iter().any(|t| {
        t.slot == slot
            && t.material
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(&setting.tray_type))
            && t.color
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(&setting.color))
    });
    if same {
        return Ok(None);
    }
    if status.state == PrinterState::Offline {
        return Err("it is offline".into());
    }
    Ok(Some((setting, busy(&status.state))))
}

/// The question to put to the owner before this assignment may go ahead: it would
/// write to the printer, and the spool doesn't match the slot (or the guard says the
/// material or tray differs).
pub async fn confirmation(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    spool: &SpoolFacts,
    warnings: &[GuardWarning],
) -> Option<String> {
    let (setting, _) = planned(state, printer, slot, spool).await.ok().flatten()?;
    let status = state.driver_manager.get_status(printer.id).await?;
    let fits = ams::slots_of(&status)
        .get(&slot)
        .is_none_or(|s| ams::still_fits(spool, s));
    let warned = warnings
        .iter()
        .any(|w| matches!(w.code, GuardCode::TrayMismatch | GuardCode::Material));
    (!fits || warned).then(|| {
        format!(
            "Set {} to {} #{}?",
            ams_slot_label(slot),
            setting.tray_type,
            setting.color
        )
    })
}

/// Set `slot` on the printer to `spool`, if the printer lets its AMS be set. The
/// assignment in Foreman stands either way: a write that doesn't happen is said in
/// Attention. Ask [`confirmation`] first.
pub async fn write_slot(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    spool: &SpoolFacts,
    user: Option<&str>,
) -> PrinterWrite {
    drop_queued(&state.foreman_db.pool, printer.id, slot).await;
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return PrinterWrite::Unchanged;
    }
    let done = match planned(state, printer, slot, spool).await {
        Ok(Some((setting, wait))) => {
            dispatch(state, printer.id, setting, Some(spool.id), wait, user).await
        }
        Ok(None) => Ok(PrinterWrite::Unchanged),
        Err(why) => Err(why),
    };
    report(state, printer, slot, done).await
}

/// Put `slot` back to what it reported before an assignment that is being undone.
/// `spool_id` is what Foreman now has in the slot again.
pub async fn restore(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    material: &str,
    color: &str,
    spool_id: Option<i64>,
    user: Option<&str>,
) -> PrinterWrite {
    drop_queued(&state.foreman_db.pool, printer.id, slot).await;
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return PrinterWrite::Unchanged;
    }
    let status = state.driver_manager.get_status(printer.id).await;
    let done = match (status, ams::tray_setting(material, color, slot)) {
        (Some(s), _) if tagged(&s, slot) != Some(false) => Ok(PrinterWrite::Unchanged),
        (Some(s), Ok(setting)) if s.state != PrinterState::Offline => {
            dispatch(state, printer.id, setting, spool_id, busy(&s.state), user).await
        }
        (_, Err(why)) => Err(why),
        _ => Err("it is offline".into()),
    };
    report(state, printer, slot, done).await
}

async fn dispatch(
    state: &AppState,
    printer_id: i64,
    setting: AmsSlotSetting,
    spool_id: Option<i64>,
    wait: bool,
    user: Option<&str>,
) -> Result<PrinterWrite, String> {
    if !wait {
        state
            .driver_manager
            .set_ams_filament(printer_id, setting, user)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(PrinterWrite::Written);
    }
    let status = state.driver_manager.get_status(printer_id).await;
    let tray = status.and_then(|s| s.ams_trays.into_iter().find(|t| t.slot == setting.slot));
    let pool = &state.foreman_db.pool;
    let mut queued = queue(pool, printer_id).await.map_err(|e| e.to_string())?;
    queued.insert(
        setting.slot,
        Queued {
            spool_id,
            tray_material: tray.as_ref().and_then(|t| t.material.clone()),
            tray_color: tray.and_then(|t| t.color),
            tray_info_idx: setting.tray_info_idx,
            tray_type: setting.tray_type,
            color: setting.color,
            nozzle_temp_min: setting.nozzle_temp_min,
            nozzle_temp_max: setting.nozzle_temp_max,
        },
    );
    save_queue(pool, printer_id, &queued)
        .await
        .map_err(|e| e.to_string())?;
    Ok(PrinterWrite::Queued)
}

/// Clear or raise the slot's "not set on the printer" item.
async fn report(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    done: Result<PrinterWrite, String>,
) -> PrinterWrite {
    let kind = format!("{}:{slot}", ams_engine::KIND_WRITE);
    let pool = &state.foreman_db.pool;
    match done {
        Ok(w) => {
            usage_engine::clear(pool, &state.bus_tx, Some(printer.id), &kind).await;
            w
        }
        Err(why) => {
            let title = format!(
                "{}: {} is not set on the printer: {why}",
                printer.name,
                ams_slot_label(slot)
            );
            usage_engine::raise(
                pool,
                &state.bus_tx,
                Some(printer.id),
                &kind,
                &title,
                None,
                None,
            )
            .await;
            PrinterWrite::Failed
        }
    }
}

/// Send the writes that waited, once a printer is no longer printing.
pub(crate) async fn flush(
    state: &AppState,
    printer_id: i64,
    status: &PrinterStatus,
) -> Result<(), AppError> {
    if busy(&status.state) || status.state == PrinterState::Offline {
        return Ok(());
    }
    let pool = &state.foreman_db.pool;
    let queued = queue(pool, printer_id).await?;
    if queued.is_empty() {
        return Ok(());
    }
    let printer = repo::printer::get(pool, printer_id).await?;
    let assigned = repo::printer_spool::list(pool, printer_id).await?;
    for (slot, q) in queued {
        // Out before it is sent: a queued write goes out at most once.
        drop_queued(pool, printer_id, slot).await;
        let tray = status.ams_trays.iter().find(|t| t.slot == slot);
        let now = assigned.iter().find(|(t, _)| *t == slot).map(|(_, s)| *s);
        let unchanged = now == q.spool_id
            && tagged(status, slot) == Some(false)
            && tray.and_then(|t| t.material.clone()) == q.tray_material
            && tray.and_then(|t| t.color.clone()) == q.tray_color;
        if !can_write(&printer) || !unchanged {
            continue;
        }
        let done = dispatch(state, printer_id, q.setting(slot), q.spool_id, false, None).await;
        report(state, &printer, slot, done).await;
        let _ = state.bus_tx.send(ServerEvent::SpoolLoaded {
            printer_id,
            tool: slot,
            spool_id: now,
        });
    }
    Ok(())
}

/// Listen for printers finishing, to send what waited.
pub fn start(state: AppState) {
    let mut rx = state.bus_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let (printer_id, status) = match rx.recv().await {
                Ok(ServerEvent::PrinterStatus { printer_id, status }) => (printer_id, status),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            };
            if status.tray_identity.is_empty() {
                continue;
            }
            if let Err(e) = flush(&state, printer_id, &status).await {
                warn!(printer_id, "queued AMS write: {e}");
            }
        }
    });
}
