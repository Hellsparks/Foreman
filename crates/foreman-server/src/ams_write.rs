//! Telling the printer what the owner picked: after a spool is assigned to an AMS slot
//! in Foreman, the slot is set to that material and colour (`ams_filament_setting`), so
//! it is entered once. Happens whenever the printer allows control over LAN (there is
//! no switch); never for a spool the AMS read by RFID, never during a print. A spool
//! that doesn't match what the slot reports is only written after the owner confirmed
//! the exact change.

use foreman_core::{
    ams,
    domain::{FirmwareKind, Printer},
    driver::AmsSlotSetting,
    drivers::bambu_control::{lan_control, EXTERNAL_SLOT},
    events::PrinterState,
    filament::{ams_slot_label, GuardCode, GuardWarning, SpoolFacts},
};

use crate::{ams_engine, state::AppState, usage_engine};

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

/// What assigning `spool` to `slot` would send now. `Ok(None)` = nothing to write,
/// `Err` = there is something to write but it can't be.
async fn planned(
    state: &AppState,
    printer: &Printer,
    slot: u32,
    spool: &SpoolFacts,
) -> Result<Option<AmsSlotSetting>, String> {
    // The external holder is never written: nothing tells whether it holds anything.
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return Ok(None);
    }
    let Some(status) = state.driver_manager.get_status(printer.id).await else {
        return Err("the printer has not reported yet".into());
    };
    // Only a slot the printer says is loaded, and never one holding a Bambu tag: the
    // AMS knows that spool better than Foreman does.
    let Some(identity) = status.tray_identity.iter().find(|i| i.slot == slot) else {
        return Ok(None);
    };
    if identity.identity == "empty" || identity.identity == "rfid" || identity.tray_uuid.is_some() {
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
    if matches!(
        status.state,
        PrinterState::Printing | PrinterState::Paused | PrinterState::Offline
    ) {
        return Err("it is printing or offline".into());
    }
    Ok(Some(setting))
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
    let setting = planned(state, printer, slot, spool).await.ok().flatten()?;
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
) {
    if !can_write(printer) || slot == EXTERNAL_SLOT {
        return;
    }
    let kind = format!("{}:{slot}", ams_engine::KIND_WRITE);
    let pool = &state.foreman_db.pool;
    let sent = match planned(state, printer, slot, spool).await {
        Ok(Some(setting)) => send(state, printer.id, setting, user).await,
        Ok(None) => Ok(()),
        Err(why) => Err(why),
    };
    match sent {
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

async fn send(
    state: &AppState,
    printer_id: i64,
    setting: AmsSlotSetting,
    user: Option<&str>,
) -> Result<(), String> {
    state
        .driver_manager
        .set_ams_filament(printer_id, setting, user)
        .await
        .map_err(|e| e.to_string())
}
