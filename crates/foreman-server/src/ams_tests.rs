//! The AMS engine against a real Foreman database and Spoolman: what happens to slot
//! assignments and questions as the reported slots change.

use foreman_core::{
    domain::{AttentionItem, FirmwareKind},
    events::{AmsTray, PrinterStatus, TrayIdentity},
    repo,
};

use crate::{
    ams_engine::{observe, Ctx, Seen},
    spools,
    spools_tests::{add_printer, add_spool, idle, setup},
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
        let sm = self.state.tracking.store().expect("sm");
        let ctx = Ctx {
            pool: &self.state.foreman_db.pool,
            sm,
            bus: &self.state.bus_tx,
        };
        observe(&ctx, &mut self.seen, self.printer, &report(slots))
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
