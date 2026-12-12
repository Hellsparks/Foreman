//! Telling the printer what the owner picked: after a spool is assigned to an AMS slot
//! in Foreman, the slot is set to that material and colour (`ams_filament_setting`), so
//! it is entered once. Off unless switched on for that printer; never for a spool the
//! AMS read by RFID, never during a print.

use foreman_core::{
    ams,
    domain::{FirmwareKind, Printer},
    drivers::bambu_control::EXTERNAL_SLOT,
    error::AppError,
    events::PrinterState,
    filament::{ams_slot_label, SpoolFacts},
    repo,
};
use sqlx::SqlitePool;

use crate::{ams_engine, state::AppState, usage_engine};

fn setting_key(printer_id: i64) -> String {
    format!("ams.write.{printer_id}")
}

pub async fn enabled(pool: &SqlitePool, printer_id: i64) -> Result<bool, AppError> {
    let raw = repo::setting::get(pool, &setting_key(printer_id)).await?;
    Ok(raw.as_deref() == Some("1"))
}

pub async fn set_enabled(pool: &SqlitePool, printer_id: i64, on: bool) -> Result<(), AppError> {
    repo::setting::set(pool, &setting_key(printer_id), if on { "1" } else { "0" }).await
}

/// Set `slot` on the printer to `spool`, if this printer writes to its AMS. The
/// assignment in Foreman stands either way: a write that doesn't happen is said in
/// Attention.
pub async fn write_slot(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    spool: &SpoolFacts,
    user: Option<&str>,
) {
    // The external holder is never written: nothing tells whether it holds anything.
    if printer.firmware != FirmwareKind::Bambu || slot == EXTERNAL_SLOT {
        return;
    }
    let kind = format!("{}:{slot}", ams_engine::KIND_WRITE);
    let pool = &state.foreman_db.pool;
    match try_write(state, printer.id, slot, spool, user).await {
        Ok(()) => usage_engine::clear(pool, &state.bus_tx, Some(printer.id), &kind).await,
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
        }
    }
}

/// `Ok` = written, or nothing to write.
async fn try_write(
    state: &AppState,
    printer_id: i64,
    slot: u32,
    spool: &SpoolFacts,
    user: Option<&str>,
) -> Result<(), String> {
    let pool = &state.foreman_db.pool;
    if !enabled(pool, printer_id).await.map_err(|e| e.to_string())? {
        return Ok(());
    }
    let Some(status) = state.driver_manager.get_status(printer_id).await else {
        return Err("the printer has not reported yet".into());
    };
    // Only a slot the printer says is loaded, and never one holding a Bambu tag: the
    // AMS knows that spool better than Foreman does.
    let Some(identity) = status.tray_identity.iter().find(|i| i.slot == slot) else {
        return Ok(());
    };
    if identity.identity == "empty" || identity.identity == "rfid" || identity.tray_uuid.is_some() {
        return Ok(());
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
        return Ok(());
    }
    if matches!(
        status.state,
        PrinterState::Printing | PrinterState::Paused | PrinterState::Offline
    ) {
        return Err("it is printing or offline".into());
    }
    state
        .driver_manager
        .set_ams_filament(printer_id, setting, user)
        .await
        .map_err(|e| e.to_string())
}
