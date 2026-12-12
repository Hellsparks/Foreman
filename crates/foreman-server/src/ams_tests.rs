//! The AMS engine against a real Foreman database and Spoolman: what happens to slot
//! assignments and questions as the reported slots change.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use foreman_core::{
    domain::{AttentionItem, FirmwareKind},
    driver::{AmsSlotSetting, PrinterCapabilities, PrinterCommand, PrinterDriver, PrinterFile},
    error::AppError,
    events::{AmsTray, PrinterState, PrinterStatus, TrayIdentity},
    repo,
};
use serde_json::json;

use crate::{
    ams_engine::{observe, Ctx, Seen},
    ams_write, spools,
    spools_tests::{add_printer, add_spool, call, idle, setup, MockKlipper},
    state::AppState,
};

/// One slot of a report: `None` = empty, else (material, colour, tray uuid).
type Tray<'a> = Option<(&'a str, &'a str, Option<&'a str>)>;

fn report(slots: &[(u32, Tray)]) -> PrinterStatus {
    let mut s = idle();
    for (slot, tray) in slots {
        let mut i = TrayIdentity {
            slot: *slot,
            identity: "empty".into(),
            ..Default::default()
        };
        if let Some((material, color, uuid)) = tray {
            i.identity = if uuid.is_some() { "rfid" } else { "reported" }.into();
            i.tray_uuid = uuid.map(str::to_owned);
            s.ams_trays.push(AmsTray {
                slot: *slot,
                color: Some((*color).into()),
                material: Some((*material).into()),
                remaining: None,
            });
        }
        s.tray_identity.push(i);
    }
    s
}

struct Rig {
    _dir: tempfile::TempDir,
    state: AppState,
    printer: i64,
    seen: Seen,
}

impl Rig {
    async fn new() -> Self {
        let (dir, _app, state, _token) = setup().await;
        let printer = add_printer(&state, "P1S", FirmwareKind::Bambu).await;
        Rig {
            _dir: dir,
            state,
            printer,
            seen: Seen::new(),
        }
    }

    fn sm(&self) -> &spools::Spoolman {
        self.state.tracking.store().expect("sm")
    }

    async fn spool(&self, material: &str, color: &str) -> i64 {
        add_spool(self.sm(), material, color, 800.0).await
    }

    async fn see(&mut self, slots: &[(u32, Tray<'_>)]) {
        self.see_status(&report(slots)).await;
    }

    async fn see_status(&mut self, status: &PrinterStatus) {
        let sm = self.state.tracking.store().expect("sm");
        let ctx = Ctx {
            pool: &self.state.foreman_db.pool,
            sm,
            bus: &self.state.bus_tx,
        };
        observe(&ctx, &mut self.seen, self.printer, status)
            .await
            .expect("observe");
    }

    /// Forget the cache, as a server restart does.
    fn restart(&mut self) {
        self.seen.clear();
    }

    async fn assign(&self, slot: u32, spool: i64) {
        repo::printer_spool::set(&self.state.foreman_db.pool, self.printer, slot, Some(spool))
            .await
            .expect("assign");
    }

    async fn assigned(&self) -> Vec<(u32, i64)> {
        repo::printer_spool::list(&self.state.foreman_db.pool, self.printer)
            .await
            .expect("list")
    }

    async fn questions(&self) -> Vec<AttentionItem> {
        repo::attention::list_active(&self.state.foreman_db.pool)
            .await
            .expect("attention")
            .into_iter()
            .filter(|a| a.kind.starts_with("ams_"))
            .collect()
    }
}

const PLA_WHITE: Tray<'static> = Some(("PLA", "FFFFFF", None));
const PLA_BLACK: Tray<'static> = Some(("PLA", "000000", None));
const PETG_RED: Tray<'static> = Some(("PETG", "FF0000", None));

#[tokio::test]
async fn removing_a_spool_unassigns_it() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.assign(0, white).await;
    // First sight keeps what the owner assigned.
    r.see(&[(0, PLA_WHITE)]).await;
    assert_eq!(r.assigned().await, [(0, white)]);
    r.see(&[(0, None)]).await;
    assert!(r.assigned().await.is_empty());
}

#[tokio::test]
async fn a_change_keeps_the_spool_only_while_it_fits() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.see(&[(0, PLA_WHITE)]).await;
    r.assign(0, white).await;
    // A slightly different white is still this spool.
    r.see(&[(0, Some(("PLA", "F8F8F8", None)))]).await;
    assert_eq!(r.assigned().await, [(0, white)]);
    r.see(&[(0, PETG_RED)]).await;
    assert!(r.assigned().await.is_empty());
}

#[tokio::test]
async fn a_slot_missing_from_a_report_is_unchanged_and_a_restart_still_sees_a_swap() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.see(&[(0, PLA_WHITE), (1, PETG_RED)]).await;
    r.assign(0, white).await;
    r.see(&[(1, PETG_RED)]).await;
    assert_eq!(r.assigned().await, [(0, white)]);
    r.restart();
    r.see(&[(0, PLA_BLACK)]).await;
    assert!(r.assigned().await.is_empty());
}

/// The A1 reports the slot's previous colour for a while after an insert, until the
/// owner sets the new one: the open question has to follow.
#[tokio::test]
async fn the_question_follows_the_colour_set_after_an_insert() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    let black = r.spool("PLA", "000000").await;
    r.see(&[(0, None)]).await;

    r.see(&[(0, PLA_WHITE)]).await;
    let stale = r.questions().await;
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].kind, "ams_confirm:0");
    assert!(
        stale[0].title.contains(&format!("#{white} ")),
        "{}",
        stale[0].title
    );

    r.see(&[(0, PLA_BLACK)]).await;
    let real = r.questions().await;
    assert_eq!(real.len(), 1);
    assert!(
        real[0].title.contains(&format!("#{black} ")),
        "{}",
        real[0].title
    );
    // A new item, so the Attention row fetches the suggestion again.
    assert_ne!(real[0].id, stale[0].id);
    assert!(r.assigned().await.is_empty());

    // The same colour again is not another question.
    r.see(&[(0, PLA_BLACK)]).await;
    let again = r.questions().await;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, real[0].id);
}

const TAG: &str = "0123456789ABCDEF0123456789ABCDEF";
const BAMBU_PLA: Tray<'static> = Some(("PLA", "FFFFFF", Some(TAG)));

#[tokio::test]
async fn a_known_tag_assigns_its_spool_and_takes_it_from_elsewhere() {
    let mut r = Rig::new().await;
    let other = r.spool("PLA", "ffffff").await;
    let white = r.spool("PLA", "ffffff").await;
    spools::set_tray_uuid(r.sm(), white, TAG)
        .await
        .expect("tag");
    r.assign(1, white).await;
    r.assign(0, other).await;
    r.see(&[(0, BAMBU_PLA)]).await;
    assert_eq!(r.assigned().await, [(0, white)]);
    assert!(r.questions().await.is_empty());
    // It moves with the physical spool.
    r.see(&[(0, None), (2, BAMBU_PLA)]).await;
    assert_eq!(r.assigned().await, [(2, white)]);
}

#[tokio::test]
async fn an_unknown_tag_asks_which_spool_once() {
    let mut r = Rig::new().await;
    r.see(&[(0, BAMBU_PLA)]).await;
    r.restart();
    r.see(&[(0, BAMBU_PLA)]).await;
    let q = r.questions().await;
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].kind, "ams_new_spool:0");
    assert_eq!(q[0].title, "P1S: new Bambu spool in AMS 1 · slot 1");
    r.see(&[(0, None)]).await;
    assert!(r.questions().await.is_empty());
}

#[tokio::test]
async fn a_tag_belongs_to_one_spool() {
    let r = Rig::new().await;
    let a = r.spool("PLA", "ffffff").await;
    let b = r.spool("PLA", "ffffff").await;
    spools::set_tray_uuid(r.sm(), a, TAG).await.expect("tag");
    spools::set_tray_uuid(r.sm(), b, TAG).await.expect("tag");
    let held: Vec<i64> = spools::all(r.sm(), true)
        .await
        .expect("all")
        .into_iter()
        .filter(|s| s.tray_uuid.as_deref() == Some(TAG))
        .map(|s| s.id)
        .collect();
    assert_eq!(held, [b]);
}

#[tokio::test]
async fn one_fitting_spool_is_offered_never_assigned() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.spool("PLA", "000000").await;
    r.see(&[(0, PLA_WHITE)]).await;
    assert!(r.assigned().await.is_empty());
    let q = r.questions().await;
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].kind, "ams_confirm:0");
    assert!(
        q[0].title
            .starts_with(&format!("P1S: is it #{white} PLA Test")),
        "{}",
        q[0].title
    );
}

#[tokio::test]
async fn none_or_several_fitting_spools_ask_which() {
    let mut r = Rig::new().await;
    r.spool("PLA", "ffffff").await;
    r.spool("PLA", "ffffff").await;
    r.see(&[(0, PLA_WHITE), (1, PETG_RED)]).await;
    let mut kinds: Vec<String> = r.questions().await.into_iter().map(|q| q.kind).collect();
    kinds.sort();
    assert_eq!(kinds, ["ams_which:0", "ams_which:1"]);
}

#[tokio::test]
async fn a_spool_in_another_slot_is_not_offered() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.assign(3, white).await;
    r.see(&[(0, PLA_WHITE)]).await;
    assert_eq!(r.questions().await[0].kind, "ams_which:0");
}

#[tokio::test]
async fn the_answer_assigns_the_spool_stores_the_tag_and_closes_the_question() {
    let (_dir, app, state, token) = setup().await;
    let printer = add_printer(&state, "P1S", FirmwareKind::Bambu).await;
    let sm = state.tracking.store().expect("sm");
    let white = add_spool(sm, "PLA", "ffffff", 800.0).await;
    state
        .driver_manager
        .insert_test_driver(
            printer,
            MockKlipper::new(None),
            PrinterCapabilities::default(),
            Some(report(&[(0, BAMBU_PLA)])),
        )
        .await;
    let ctx = Ctx {
        pool: &state.foreman_db.pool,
        sm,
        bus: &state.bus_tx,
    };
    observe(&ctx, &mut Seen::new(), printer, &report(&[(0, BAMBU_PLA)]))
        .await
        .expect("observe");

    let uri = format!("/api/printers/{printer}/ams/0");
    let (status, q) = call(&app, "GET", &uri, &token, None).await;
    assert_eq!(status, 200, "{q}");
    assert_eq!(q["identity"]["identity"], "rfid");
    assert_eq!(q["spools"][0]["id"], white);
    let (status, b) = call(
        &app,
        "POST",
        &format!("{uri}/assign"),
        &token,
        Some(json!({ "spool_id": white })),
    )
    .await;
    assert_eq!(status, 200, "{b}");
    assert_eq!(b["tray_uuid"], TAG);
    assert_eq!(
        repo::printer_spool::list(&state.foreman_db.pool, printer)
            .await
            .expect("list"),
        [(0, white)]
    );
    assert!(repo::attention::list_active(&state.foreman_db.pool)
        .await
        .expect("attention")
        .iter()
        .all(|a| !a.kind.starts_with("ams_")));
}

#[tokio::test]
async fn an_ams_amount_outside_the_range_asks_once() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await; // 800 g left
    spools::set_tray_uuid(r.sm(), white, TAG)
        .await
        .expect("tag");
    let read = |percent: u8, state: PrinterState| {
        let mut s = report(&[(0, BAMBU_PLA)]);
        s.state = state;
        s.ams_trays[0].remaining = Some(percent);
        s.tray_identity[0].weight_g = Some(1000);
        s
    };
    // While printing nothing is compared.
    r.see_status(&read(40, PrinterState::Printing)).await;
    assert!(r.questions().await.is_empty());
    // 80 % of 1000 g is what Foreman has.
    r.see_status(&read(80, PrinterState::Idle)).await;
    assert!(r.questions().await.is_empty());
    r.see_status(&read(40, PrinterState::Idle)).await;
    let q = r.questions().await;
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].kind, "ams_remain:0");
    // Dismissed: not raised again while it stays wrong.
    repo::attention::dismiss(&r.state.foreman_db.pool, q[0].id)
        .await
        .expect("dismiss");
    r.see_status(&read(40, PrinterState::Idle)).await;
    assert!(r.questions().await.is_empty());
    // Agreeing again, then off again, asks again.
    r.see_status(&read(80, PrinterState::Idle)).await;
    r.see_status(&read(40, PrinterState::Idle)).await;
    assert_eq!(r.questions().await.len(), 1);
}

#[tokio::test]
async fn the_external_holder_is_never_acted_on() {
    let mut r = Rig::new().await;
    let white = r.spool("PLA", "ffffff").await;
    r.assign(254, white).await;
    r.see(&[(254, PETG_RED)]).await;
    r.see(&[(254, PLA_BLACK)]).await;
    assert_eq!(r.assigned().await, [(254, white)]);
    assert!(r.questions().await.is_empty());
}

/// Stands in for the MQTT connection: records what the slot was told.
#[derive(Default)]
struct WriteMock {
    sent: Mutex<Vec<AmsSlotSetting>>,
    refuses: bool,
}

#[async_trait]
impl PrinterDriver for WriteMock {
    async fn connect(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(PrinterCapabilities::default())
    }
    async fn disconnect(&self) -> Result<(), AppError> {
        Ok(())
    }
    async fn probe_capabilities(&self) -> Result<PrinterCapabilities, AppError> {
        Ok(PrinterCapabilities::default())
    }
    async fn send_command(&self, _cmd: PrinterCommand) -> Result<(), AppError> {
        panic!("only the slot setting is sent")
    }
    async fn list_files(&self, _p: Option<&str>) -> Result<Vec<PrinterFile>, AppError> {
        Ok(vec![])
    }
    async fn upload_file(&self, _p: &str, _d: Vec<u8>) -> Result<(), AppError> {
        Ok(())
    }
    async fn delete_file(&self, _p: &str) -> Result<(), AppError> {
        Ok(())
    }
    async fn start_print(&self, _p: &str) -> Result<(), AppError> {
        panic!("tests never start a print")
    }
    async fn current_status(&self) -> Result<PrinterStatus, AppError> {
        Ok(idle())
    }
    async fn set_ams_filament(&self, setting: AmsSlotSetting) -> Result<(), AppError> {
        self.sent
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(setting);
        if self.refuses {
            return Err(AppError::Driver("the printer said no".into()));
        }
        Ok(())
    }
}

/// Assign a blue PETG spool to slot 1 (which reports white PLA unless `status` says
/// otherwise) and tell what was sent and what Attention says about writing.
async fn assign_with(
    control: bool,
    status: PrinterStatus,
    refuses: bool,
) -> (Vec<AmsSlotSetting>, Vec<String>) {
    let (_dir, app, state, token) = setup().await;
    let printer = add_printer(&state, "A1", FirmwareKind::Bambu).await;
    // Without Developer Mode (and no firmware reported) the printer is watch only.
    if control {
        let developer =
            serde_json::from_value(json!({ "lan_developer_mode": true })).expect("update");
        repo::printer::update(&state.foreman_db.pool, printer, developer)
            .await
            .expect("developer mode");
    }
    let sm = state.tracking.store().expect("sm");
    let blue = add_spool(sm, "PETG", "0086d6", 800.0).await;
    let mock = Arc::new(WriteMock {
        refuses,
        ..Default::default()
    });
    state
        .driver_manager
        .insert_test_driver(
            printer,
            mock.clone(),
            PrinterCapabilities::default(),
            Some(status),
        )
        .await;
    let uri = format!("/api/printers/{printer}/ams/1/assign");
    let body = Some(json!({ "spool_id": blue, "confirm_write": true }));
    let (code, b) = call(&app, "POST", &uri, &token, body).await;
    assert_eq!(code, 200, "{b}");
    // Whatever happens on the printer, Foreman keeps the assignment.
    assert_eq!(
        repo::printer_spool::list(&state.foreman_db.pool, printer)
            .await
            .expect("list"),
        [(1, blue)]
    );
    let notes = repo::attention::list_active(&state.foreman_db.pool)
        .await
        .expect("attention")
        .into_iter()
        .filter(|a| a.kind == "ams_write:1")
        .map(|a| a.title)
        .collect();
    let sent = mock.sent.lock().unwrap_or_else(|p| p.into_inner()).clone();
    (sent, notes)
}

#[tokio::test]
async fn an_assigned_spool_is_written_to_the_slot_when_the_printer_allows_it() {
    let (sent, notes) = assign_with(false, report(&[(1, PLA_WHITE)]), false).await;
    assert!(sent.is_empty() && notes.is_empty());

    let (sent, notes) = assign_with(true, report(&[(1, PLA_WHITE)]), false).await;
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].slot, 1);
    assert_eq!(sent[0].tray_type, "PETG");
    assert_eq!(sent[0].tray_info_idx, "GFG99");
    assert_eq!(sent[0].color, "0086D6");
}

#[tokio::test]
async fn nothing_is_written_to_an_rfid_slot_or_one_that_already_says_it() {
    let tagged = report(&[(1, BAMBU_PLA)]);
    let (sent, notes) = assign_with(true, tagged, false).await;
    assert!(sent.is_empty() && notes.is_empty());

    let same = report(&[(1, Some(("PETG", "0086D6", None)))]);
    let (sent, notes) = assign_with(true, same, false).await;
    assert!(sent.is_empty() && notes.is_empty());
}

/// A Bambu that allows control, whose slot 1 reports white PLA.
async fn writing_rig() -> (
    tempfile::TempDir,
    axum::Router,
    AppState,
    String,
    i64,
    Arc<WriteMock>,
) {
    let (dir, app, state, token) = setup().await;
    let printer = add_printer(&state, "A1", FirmwareKind::Bambu).await;
    let developer = serde_json::from_value(json!({ "lan_developer_mode": true })).expect("update");
    repo::printer::update(&state.foreman_db.pool, printer, developer)
        .await
        .expect("developer mode");
    let mock = Arc::new(WriteMock::default());
    state
        .driver_manager
        .insert_test_driver(
            printer,
            mock.clone(),
            PrinterCapabilities::default(),
            Some(report(&[(1, PLA_WHITE)])),
        )
        .await;
    (dir, app, state, token, printer, mock)
}

fn sends(mock: &WriteMock) -> usize {
    mock.sent.lock().unwrap_or_else(|p| p.into_inner()).len()
}

#[tokio::test]
async fn a_mismatched_spool_is_neither_loaded_nor_written_until_confirmed() {
    let (_dir, app, state, token, printer, mock) = writing_rig().await;
    let sm = state.tracking.store().expect("sm");
    let red = add_spool(sm, "PLA", "c12e1e", 800.0).await;
    for (uri, body) in [
        (
            format!("/api/printers/{printer}/spools/load"),
            json!({ "tool": 1, "spool_id": red }),
        ),
        (
            format!("/api/printers/{printer}/ams/1/assign"),
            json!({ "spool_id": red }),
        ),
    ] {
        let before = sends(&mock);
        let (code, b) = call(&app, "POST", &uri, &token, Some(body.clone())).await;
        assert_eq!(code, 409, "{b}");
        assert_eq!(b["code"], "confirm_write");
        assert_eq!(b["error"], "Set AMS 1 · slot 2 to PLA #C12E1E?");
        assert_eq!(sends(&mock), before);
        assert!(repo::printer_spool::list(&state.foreman_db.pool, printer)
            .await
            .expect("list")
            .is_empty());

        let mut confirmed = body;
        confirmed["confirm_write"] = json!(true);
        let (code, b) = call(&app, "POST", &uri, &token, Some(confirmed)).await;
        assert_eq!(code, 200, "{b}");
        assert_eq!(sends(&mock), before + 1);
        repo::printer_spool::set(&state.foreman_db.pool, printer, 1, None)
            .await
            .expect("unassign");
    }
}

#[tokio::test]
async fn a_spool_that_matches_the_slot_needs_no_confirmation() {
    let (_dir, app, state, token, printer, mock) = writing_rig().await;
    let sm = state.tracking.store().expect("sm");
    let off_white = add_spool(sm, "PLA", "f8f8f8", 800.0).await;
    let uri = format!("/api/printers/{printer}/ams/1/assign");
    let body = Some(json!({ "spool_id": off_white }));
    let (code, b) = call(&app, "POST", &uri, &token, body).await;
    assert_eq!(code, 200, "{b}");
    assert_eq!(sends(&mock), 1);
}

#[tokio::test]
async fn a_write_that_cannot_happen_is_said_in_attention() {
    let (sent, notes) = assign_with(true, report(&[(1, PLA_WHITE)]), true).await;
    assert_eq!(sent.len(), 1);
    assert!(notes[0].contains("the printer said no"), "{notes:?}");
}

#[tokio::test]
async fn a_write_during_a_print_waits_for_the_print_to_end() {
    let (_dir, app, state, token, printer, mock) = writing_rig().await;
    let sm = state.tracking.store().expect("sm");
    let red = add_spool(sm, "PLA", "c12e1e", 800.0).await;
    let mut printing = report(&[(1, PLA_WHITE)]);
    printing.state = PrinterState::Printing;
    state
        .driver_manager
        .insert_test_driver(
            printer,
            mock.clone(),
            PrinterCapabilities::default(),
            Some(printing.clone()),
        )
        .await;
    let uri = format!("/api/printers/{printer}/spools/load");
    let body = Some(json!({ "tool": 1, "spool_id": red, "confirm_write": true }));
    let (code, b) = call(&app, "POST", &uri, &token, body).await;
    assert_eq!(code, 200, "{b}");
    assert_eq!(b["printer_write"], "queued");
    assert_eq!(b["slot"]["printer_write"], "queued");
    assert_eq!(sends(&mock), 0);

    // Still printing: still waiting.
    ams_write::flush(&state, printer, &printing)
        .await
        .expect("flush");
    assert_eq!(sends(&mock), 0);
    let done = report(&[(1, PLA_WHITE)]);
    for _ in 0..2 {
        ams_write::flush(&state, printer, &done)
            .await
            .expect("flush");
    }
    assert_eq!(sends(&mock), 1);
}

#[tokio::test]
async fn a_queued_write_is_dropped_when_the_slot_changed_during_the_print() {
    let (_dir, app, state, token, printer, mock) = writing_rig().await;
    let sm = state.tracking.store().expect("sm");
    let red = add_spool(sm, "PLA", "c12e1e", 800.0).await;
    let mut printing = report(&[(1, PLA_WHITE)]);
    printing.state = PrinterState::Printing;
    state
        .driver_manager
        .insert_test_driver(
            printer,
            mock.clone(),
            PrinterCapabilities::default(),
            Some(printing),
        )
        .await;
    let uri = format!("/api/printers/{printer}/spools/load");
    let body = Some(json!({ "tool": 1, "spool_id": red, "confirm_write": true }));
    let (code, b) = call(&app, "POST", &uri, &token, body).await;
    assert_eq!(code, 200, "{b}");
    // Another spool went in while it printed.
    let swapped = report(&[(1, Some(("PETG", "000000", None)))]);
    ams_write::flush(&state, printer, &swapped)
        .await
        .expect("flush");
    assert_eq!(sends(&mock), 0);
}

#[tokio::test]
async fn undo_puts_the_spool_and_the_printer_slot_back() {
    let (_dir, app, state, token, printer, mock) = writing_rig().await;
    let sm = state.tracking.store().expect("sm");
    let white = add_spool(sm, "PLA", "ffffff", 800.0).await;
    let red = add_spool(sm, "PLA", "c12e1e", 800.0).await;
    // White is in slot 1; red is in slot 0 and gets moved.
    for (tool, spool) in [(1, white), (0, red)] {
        repo::printer_spool::set(&state.foreman_db.pool, printer, tool, Some(spool))
            .await
            .expect("assign");
    }
    let uri = format!("/api/printers/{printer}/spools/load");
    let body = Some(json!({ "tool": 1, "spool_id": red, "confirm_write": true }));
    let (code, b) = call(&app, "POST", &uri, &token, body).await;
    assert_eq!(code, 200, "{b}");
    assert_eq!(b["printer_write"], "written");

    let undo = format!("/api/printers/{printer}/spools/undo");
    let (code, b) = call(&app, "POST", &undo, &token, Some(json!({ "tool": 1 }))).await;
    assert_eq!(code, 200, "{b}");
    assert_eq!(b["printer_write"], "written");
    let mut held = repo::printer_spool::list(&state.foreman_db.pool, printer)
        .await
        .expect("list");
    held.sort_unstable();
    assert_eq!(held, [(0, red), (1, white)]);
    let sent = mock.sent.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].tray_type, "PLA");
    assert_eq!(sent[1].color, "FFFFFF");

    // Once only.
    let (code, _) = call(&app, "POST", &undo, &token, Some(json!({ "tool": 1 }))).await;
    assert_eq!(code, 404);
}
