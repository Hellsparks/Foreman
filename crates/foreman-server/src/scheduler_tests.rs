//! Scheduler against mock printers: fleet pick order, no double dispatch, the plate
//! gate, auto-start off, start next now, reorder/move, cancel while sending.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use foreman_core::{
    compat::PrinterSnapshot,
    db::ForemanDb,
    domain::{FileMeta, QueueSource, QueueStatus, ToolUsage},
    driver::PrinterCapabilities,
    error::AppError,
    events::{AmsTray, PrinterState, PrinterStatus, ServerEvent},
    repo,
    tracking::FilamentMode,
};
use tokio::sync::{broadcast, Notify};

use crate::scheduler::{SchedEnv, Scheduler, Uploaded, PLATE_ATTENTION};

// ---------------------------------------------------------------------------
// Mock environment
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Mock {
    status: HashMap<i64, PrinterStatus>,
    files: HashMap<i64, FileMeta>,
    uploads: Vec<(i64, i64)>,
    starts: Vec<(i64, String)>,
    /// The plate each start asked for, in start order.
    start_plates: Vec<Option<u32>>,
    fail_upload: bool,
    /// Uploads are stored under another path than their name (PrusaLink 8.3).
    short_names: bool,
    caps: HashMap<i64, PrinterCapabilities>,
    deductions: Vec<(i64, f64)>,
    /// Filaments marked as having a printed swatch, one entry per call.
    swatches: Vec<i64>,
    /// Swatches labelled inside each Library file.
    in_file: HashMap<i64, Vec<i64>>,
    /// Printers whose Moonraker active spool was released.
    released: Vec<i64>,
    /// Active spools given back to Moonraker.
    restored: Vec<(i64, i64)>,
    fail_release: bool,
    /// Spools whose range was checked after a job.
    settled: Vec<i64>,
    /// Grams per mm of a spool's own filament.
    per_mm: HashMap<i64, f64>,
    mode: FilamentMode,
    /// The host's spool plugin per printer (OctoPrint-Spoolman).
    host: HashMap<i64, foreman_core::host_spool::HostSpoolState>,
    /// Printers whose start was sent without a spool.
    untracked: std::collections::HashSet<i64>,
}

struct MockEnv {
    pool: sqlx::SqlitePool,
    m: Mutex<Mock>,
    /// When set, uploads wait here until notified.
    gate: Option<Arc<Notify>>,
    /// When set, `start` makes the printer report "printing" at once, as a fast
    /// printer does (the status event races the job opened for the start command).
    report_on_start: Mutex<Option<Arc<Scheduler>>>,
}

impl MockEnv {
    fn lock(&self) -> std::sync::MutexGuard<'_, Mock> {
        self.m.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn set_state(&self, pid: i64, state: PrinterState) {
        self.lock().status.entry(pid).or_default().state = state;
    }
    fn starts(&self) -> Vec<(i64, String)> {
        self.lock().starts.clone()
    }
}

#[async_trait]
impl SchedEnv for MockEnv {
    async fn snapshots(&self) -> Vec<PrinterSnapshot> {
        let printers = repo::printer::list(&self.pool).await.unwrap_or_default();
        let m = self.lock();
        printers
            .into_iter()
            .map(|p| PrinterSnapshot {
                status: m.status.get(&p.id).cloned(),
                caps: m.caps.get(&p.id).cloned(),
                printer: p,
                loaded: vec![],
                mode: m.mode,
                reach: foreman_core::compat::Reach::Lan,
            })
            .collect()
    }
    async fn file_meta(&self, file_id: i64) -> Result<FileMeta, AppError> {
        self.lock()
            .files
            .get(&file_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("file {file_id}")))
    }
    async fn upload(&self, printer_id: i64, file_id: i64) -> Result<Uploaded, AppError> {
        if let Some(g) = &self.gate {
            g.notified().await;
        }
        let mut m = self.lock();
        if m.fail_upload {
            return Err(AppError::Driver("upload failed: mock".into()));
        }
        m.uploads.push((printer_id, file_id));
        let name = format!("file{file_id}.gcode");
        Ok(Uploaded {
            // A PrusaLink-style printer stores it under an 8.3 name.
            path: if m.short_names {
                format!("FILE{file_id}~1.GCO")
            } else {
                name.clone()
            },
            name,
        })
    }
    async fn start(
        &self,
        printer_id: i64,
        _file_id: i64,
        plate: Option<u32>,
        name: &str,
    ) -> Result<(), AppError> {
        self.lock().starts.push((printer_id, name.to_owned()));
        self.lock().start_plates.push(plate);
        let sched = self
            .report_on_start
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(sched) = sched {
            let st = PrinterStatus {
                state: PrinterState::Printing,
                filename: Some(name.to_owned()),
                ..Default::default()
            };
            self.lock().status.insert(printer_id, st.clone());
            tokio::spawn(async move {
                sched.on_status(printer_id, &st).await;
            });
        }
        Ok(())
    }
    async fn deduct(&self, spool_id: i64, grams: f64) -> Result<(), AppError> {
        self.lock().deductions.push((spool_id, grams));
        Ok(())
    }
    async fn spool_grams_per_mm(&self, spool_id: i64) -> Option<f64> {
        self.lock().per_mm.get(&spool_id).copied()
    }
    fn filament_mode(&self) -> FilamentMode {
        self.lock().mode
    }
    fn record_untracked(&self, printer_id: i64, untracked: bool) {
        let mut m = self.lock();
        if untracked {
            m.untracked.insert(printer_id);
        } else {
            m.untracked.remove(&printer_id);
        }
    }
    fn untracked(&self, printer_id: i64) -> bool {
        self.lock().untracked.contains(&printer_id)
    }
    async fn mark_swatch_printed(&self, filament_id: i64) -> Result<(), AppError> {
        self.lock().swatches.push(filament_id);
        Ok(())
    }
    async fn swatches_in_file(&self, file_id: i64) -> Vec<i64> {
        self.lock()
            .in_file
            .get(&file_id)
            .cloned()
            .unwrap_or_default()
    }
    async fn release_active_spool(&self, printer_id: i64) -> Result<(), AppError> {
        let mut m = self.lock();
        if m.fail_release {
            return Err(AppError::Driver("release failed: mock".into()));
        }
        m.released.push(printer_id);
        if let Some(c) = m.caps.get_mut(&printer_id) {
            c.spoolman_spool_id = None;
        }
        Ok(())
    }
    async fn settle_spool_range(&self, spool_id: i64) -> Result<(), AppError> {
        self.lock().settled.push(spool_id);
        Ok(())
    }
    async fn restore_active_spool(&self, printer_id: i64, spool_id: i64) -> Result<(), AppError> {
        self.lock().restored.push((printer_id, spool_id));
        Ok(())
    }
    async fn own_spoolman(&self) -> foreman_core::host_spool::OwnSpoolman {
        foreman_core::host_spool::OwnSpoolman {
            port: 7912,
            hosts: vec!["10.0.0.5".into()],
        }
    }
    async fn host_spool(
        &self,
        printer_id: i64,
    ) -> Option<foreman_core::host_spool::HostSpoolState> {
        self.lock().host.get(&printer_id).cloned()
    }
}

fn status(state: PrinterState, trays: Vec<AmsTray>) -> PrinterStatus {
    PrinterStatus {
        state,
        ams_trays: trays,
        ..Default::default()
    }
}

fn tray(material: &str, color: &str) -> AmsTray {
    AmsTray {
        slot: 0,
        color: Some(color.into()),
        material: Some(material.into()),
        remaining: None,
    }
}

fn file(material: &str, colour: &str) -> FileMeta {
    FileMeta {
        format: "gcode".into(),
        parse_status: "ok".into(),
        tools: vec![ToolUsage {
            index: 0,
            material: Some(material.into()),
            colour: Some(colour.into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

struct Rig {
    sched: Arc<Scheduler>,
    env: Arc<MockEnv>,
    pool: sqlx::SqlitePool,
    rx: broadcast::Receiver<ServerEvent>,
    _tmp: tempfile::TempDir,
}

/// Printers 1 "Alpha" (sort 0) and 2 "Bravo" (sort 1), both idle, plate clear.
async fn rig(gate: Option<Arc<Notify>>) -> Rig {
    let tmp = tempfile::TempDir::new().expect("tmp");
    let db = ForemanDb::connect(&tmp.path().join("s.db"))
        .await
        .expect("db");
    for (id, name) in [(1, "Alpha"), (2, "Bravo")] {
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, sort_order, created_at, updated_at) \
             VALUES (?, ?, 'moonraker', '[]', ?, 'x', 'x')",
        )
        .bind(id)
        .bind(name)
        .bind(id - 1)
        .execute(&db.pool)
        .await
        .expect("printer");
    }
    let env = Arc::new(MockEnv {
        pool: db.pool.clone(),
        m: Mutex::new(Mock::default()),
        gate,
        report_on_start: Mutex::new(None),
    });
    env.set_state(1, PrinterState::Idle);
    env.set_state(2, PrinterState::Idle);
    let (tx, rx) = broadcast::channel(256);
    let sched = Scheduler::new(db.pool.clone(), Arc::new(tx), env.clone());
    Rig {
        sched,
        env,
        pool: db.pool,
        rx,
        _tmp: tmp,
    }
}

impl Rig {
    fn file(&self, id: i64, meta: FileMeta) {
        self.env.lock().files.insert(id, meta);
    }
    async fn add(&self, file_id: i64, lane: Option<i64>) -> i64 {
        repo::queue::add(
            &self.pool,
            file_id,
            &format!("file{file_id}"),
            lane,
            QueueSource::Manual,
            "t",
        )
        .await
        .expect("add")
        .id
    }
    /// Run one tick and wait for its dispatches.
    async fn tick(&self) -> usize {
        let hs = self.sched.tick().await;
        let n = hs.len();
        for h in hs {
            h.await.expect("dispatch task");
        }
        n
    }
    async fn status_of(&self, id: i64) -> QueueStatus {
        repo::queue::get(&self.pool, id).await.expect("get").status
    }
    async fn lane_of(&self, id: i64) -> Option<i64> {
        repo::queue::get(&self.pool, id)
            .await
            .expect("get")
            .printer_id
    }
    async fn plate(&self, pid: i64) -> bool {
        repo::printer::get(&self.pool, pid)
            .await
            .expect("printer")
            .plate_clear
    }
    /// Report a state to the scheduler as the bus would.
    async fn report(&self, pid: i64, state: PrinterState) -> bool {
        self.env.set_state(pid, state.clone());
        let st = self
            .env
            .lock()
            .status
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        self.sched.on_status(pid, &st).await
    }
    /// Simulate a full print on `pid`: printing, then idle (finished).
    async fn finish_print(&self, pid: i64) {
        self.report(pid, PrinterState::Printing).await;
        assert!(
            self.report(pid, PrinterState::Idle).await,
            "finish must wake the loop"
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn fleet_prefers_loaded_filament_then_sort_order() {
    let r = rig(None).await;
    // Bravo has white PLA loaded; Alpha reports no trays (Klipper).
    r.env
        .lock()
        .status
        .insert(2, status(PrinterState::Idle, vec![tray("PLA", "FFFFFFFF")]));
    r.file(10, file("PLA", "#FFFFFF"));
    r.file(11, file("PLA", "#000000"));
    r.file(12, file("PLA", "#FFFFFF"));
    let f1 = r.add(10, None).await;
    let f2 = r.add(11, None).await;
    let f3 = r.add(12, None).await;

    assert_eq!(r.tick().await, 2);
    // f1 (white PLA) goes to Bravo even though Alpha sorts first; f2 takes Alpha.
    assert_eq!(r.lane_of(f1).await, Some(2));
    assert_eq!(r.lane_of(f2).await, Some(1));
    assert_eq!(r.status_of(f1).await, QueueStatus::Printing);
    assert_eq!(r.status_of(f2).await, QueueStatus::Printing);
    // f3 waits: both printers busy.
    assert_eq!(r.status_of(f3).await, QueueStatus::Waiting);
    assert_eq!(r.lane_of(f3).await, None);
    let starts = r.env.starts();
    assert_eq!(starts.len(), 2);
    assert!(starts.contains(&(2, "file10.gcode".into())));
    assert!(starts.contains(&(1, "file11.gcode".into())));
    // Fleet items record that they came from the fleet.
    assert!(repo::queue::get(&r.pool, f1).await.expect("get").from_fleet);
}

#[tokio::test]
async fn fleet_order_first_item_picks_first() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.file(11, file("PLA", "#FFFFFF"));
    let a = r.add(10, None).await;
    let b = r.add(11, None).await;
    // Only Alpha is free: Bravo is printing something else.
    r.env.set_state(2, PrinterState::Printing);
    assert_eq!(r.tick().await, 1);
    assert_eq!(
        r.lane_of(a).await,
        Some(1),
        "head of the fleet queue goes first"
    );
    assert_eq!(r.status_of(b).await, QueueStatus::Waiting);
}

#[tokio::test]
async fn a_queued_plate_reaches_the_printer() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    let a = r.add(10, Some(1)).await;
    repo::queue::set_plate(&r.pool, a, Some(3))
        .await
        .expect("plate");
    r.env.set_state(2, PrinterState::Printing);
    r.tick().await;
    assert_eq!(r.status_of(a).await, QueueStatus::Printing);
    assert_eq!(r.env.lock().start_plates, vec![Some(3)]);
    let item = repo::queue::get(&r.pool, a).await.expect("item");
    assert_eq!(item.plate, Some(3));
}

#[tokio::test]
async fn printer_queue_head_first_and_never_two_jobs() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    let a1 = r.add(10, Some(1)).await;
    let a2 = r.add(10, Some(1)).await;
    let f1 = r.add(10, None).await;
    // Bravo busy, so only Alpha matters.
    r.env.set_state(2, PrinterState::Printing);

    // Two concurrent ticks + a third after: Alpha gets exactly one job (a1).
    let (h1, h2) = tokio::join!(r.sched.tick(), r.sched.tick());
    for h in h1.into_iter().chain(h2) {
        h.await.expect("task");
    }
    r.tick().await;
    assert_eq!(r.env.starts(), vec![(1, "file10.gcode".to_owned())]);
    assert_eq!(r.status_of(a1).await, QueueStatus::Printing);
    assert_eq!(r.status_of(a2).await, QueueStatus::Waiting);
    // Alpha has its own queue, so the fleet item is not given to it.
    assert_eq!(r.status_of(f1).await, QueueStatus::Waiting);
}

#[tokio::test]
async fn plate_gate_holds_until_plate_cleared() {
    let mut r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.env.set_state(2, PrinterState::Offline);
    let a = r.add(10, Some(1)).await;
    let b = r.add(10, Some(1)).await;

    // a starts; the dispatcher closes the plate gate.
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.status_of(a).await, QueueStatus::Printing);
    assert!(!r.plate(1).await);

    // The print finishes: a is done, plate stays dirty, Attention is raised.
    r.finish_print(1).await;
    assert_eq!(r.status_of(a).await, QueueStatus::Done);
    assert!(!r.plate(1).await);
    let att = repo::attention::get_active_by_printer_kind(&r.pool, 1, PLATE_ATTENTION)
        .await
        .expect("q")
        .expect("plate attention raised");
    assert!(att.title.contains("clear the plate"), "{}", att.title);
    let mut saw_added = false;
    while let Ok(ev) = r.rx.try_recv() {
        if matches!(ev, ServerEvent::AttentionAdded { ref item } if item.kind == PLATE_ATTENTION) {
            saw_added = true;
        }
    }
    assert!(saw_added, "attention.added must be broadcast");

    // Printer idle, b waiting: the gate holds it.
    assert_eq!(r.tick().await, 0);
    assert_eq!(r.tick().await, 0);
    assert_eq!(r.status_of(b).await, QueueStatus::Waiting);
    assert_eq!(r.env.starts().len(), 1);

    // "Plate cleared" releases it.
    r.sched.plate_cleared(1).await.expect("plate cleared");
    assert!(r.plate(1).await);
    assert!(
        repo::attention::get_active_by_printer_kind(&r.pool, 1, PLATE_ATTENTION)
            .await
            .expect("q")
            .is_none()
    );
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.status_of(b).await, QueueStatus::Printing);
    assert_eq!(r.env.starts().len(), 2);
}

#[tokio::test]
async fn print_finished_outside_the_queue_also_closes_the_gate() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.env.set_state(2, PrinterState::Offline);
    // A print started elsewhere (Mainsail) finishes on Alpha.
    r.finish_print(1).await;
    assert!(!r.plate(1).await);
    let a = r.add(10, None).await;
    assert_eq!(r.tick().await, 0);
    assert_eq!(r.status_of(a).await, QueueStatus::Waiting);
    r.sched.plate_cleared(1).await.expect("cleared");
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.lane_of(a).await, Some(1));
}

#[tokio::test]
async fn auto_start_off_is_respected_and_start_next_dry_run_keeps_item() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    sqlx::query("UPDATE printer SET auto_start_from_queue = 0")
        .execute(&r.pool)
        .await
        .expect("off");
    let a = r.add(10, Some(1)).await;
    let f = r.add(10, None).await;
    assert_eq!(r.tick().await, 0);
    assert_eq!(r.status_of(a).await, QueueStatus::Waiting);
    assert_eq!(r.status_of(f).await, QueueStatus::Waiting);

    // Start next now, dry run: uploads, starts nothing, item stays waiting.
    let s = r.sched.start_next(1, false, true).await.expect("dry run");
    assert!(s.dry_run);
    assert_eq!(s.item_id, a);
    assert_eq!(r.env.lock().uploads, vec![(1, 10)]);
    assert!(r.env.starts().is_empty());
    assert_eq!(r.status_of(a).await, QueueStatus::Waiting);

    // Real start next: a prints on Alpha despite auto-start off.
    r.sched.start_next(1, false, false).await.expect("start");
    assert_eq!(r.status_of(a).await, QueueStatus::Printing);
    // Second start next on the same printer is refused.
    assert!(r.sched.start_next(1, true, false).await.is_err());

    // Bravo: empty own queue → takes the fleet head; plate dirty needs confirm.
    repo::printer::set_plate_clear(&r.pool, 2, false)
        .await
        .expect("plate");
    assert!(r.sched.start_next(2, false, false).await.is_err());
    r.sched.start_next(2, true, false).await.expect("confirmed");
    assert_eq!(r.lane_of(f).await, Some(2));
    assert_eq!(r.status_of(f).await, QueueStatus::Printing);
}

#[tokio::test]
async fn move_between_lanes_changes_who_prints_it() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.file(11, file("PLA", "#FFFFFF"));
    r.env.set_state(1, PrinterState::Printing);
    r.env.set_state(2, PrinterState::Printing);
    let a = r.add(10, Some(1)).await;
    let b = r.add(11, Some(1)).await;
    // Reorder: b before a; then move a to Bravo; then b to the fleet.
    repo::queue::move_to(&r.pool, b, Some(1), 0)
        .await
        .expect("reorder");
    assert_eq!(
        repo::queue::list_waiting(&r.pool, Some(1))
            .await
            .expect("l")
            .iter()
            .map(|i| i.id)
            .collect::<Vec<_>>(),
        vec![b, a]
    );
    repo::queue::move_to(&r.pool, a, Some(2), 0)
        .await
        .expect("move");
    repo::queue::move_to(&r.pool, b, None, 0)
        .await
        .expect("to fleet");
    // Only Bravo frees up: it takes its own a; b (fleet) waits for the next printer.
    r.env.set_state(2, PrinterState::Idle);
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.env.starts(), vec![(2, "file10.gcode".to_owned())]);
    r.env.set_state(1, PrinterState::Idle);
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.lane_of(b).await, Some(1));
}

#[tokio::test]
async fn cancelled_while_sending_never_starts() {
    let gate = Arc::new(Notify::new());
    let r = rig(Some(gate.clone())).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.env.set_state(2, PrinterState::Offline);
    let a = r.add(10, Some(1)).await;
    let hs = r.sched.tick().await;
    assert_eq!(hs.len(), 1);
    // Upload is blocked at the gate: item is sending.
    tokio::task::yield_now().await;
    assert_eq!(r.status_of(a).await, QueueStatus::Sending);
    assert_eq!(
        repo::queue::remove(&r.pool, a).await.expect("cancel"),
        repo::queue::Removed::Cancelled
    );
    // A tick meanwhile must not dispatch anything else.
    gate.notify_one();
    for h in hs {
        h.await.expect("task");
    }
    assert_eq!(r.status_of(a).await, QueueStatus::Cancelled);
    assert!(
        r.env.starts().is_empty(),
        "start must not be sent after cancel"
    );
    assert!(r.plate(1).await, "plate untouched when nothing started");
}

#[tokio::test]
async fn upload_failure_marks_item_failed_and_frees_printer() {
    let r = rig(None).await;
    r.file(10, file("PLA", "#FFFFFF"));
    r.env.set_state(2, PrinterState::Offline);
    r.env.lock().fail_upload = true;
    let a = r.add(10, Some(1)).await;
    let b = r.add(10, Some(1)).await;
    assert_eq!(r.tick().await, 1);
    let item = repo::queue::get(&r.pool, a).await.expect("get");
    assert_eq!(item.status, QueueStatus::Failed);
    assert!(item.error.as_deref().unwrap_or("").contains("mock"));
    // The failed item doesn't block the printer: b goes next once uploads work.
    r.env.lock().fail_upload = false;
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.status_of(b).await, QueueStatus::Printing);
}

#[tokio::test]
async fn incompatible_fleet_item_is_skipped_not_blocking() {
    let r = rig(None).await;
    // Bravo has only PETG loaded → Material for a PLA file; Alpha busy.
    r.env.lock().status.insert(
        2,
        status(PrinterState::Idle, vec![tray("PETG", "000000FF")]),
    );
    r.env.set_state(1, PrinterState::Printing);
    r.file(10, file("PLA", "#FFFFFF"));
    r.file(11, file("PETG", "#000000"));
    let pla = r.add(10, None).await;
    let petg = r.add(11, None).await;
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.status_of(pla).await, QueueStatus::Waiting);
    assert_eq!(r.lane_of(petg).await, Some(2));
}

/// A file Foreman sliced for Bravo never goes to Alpha from the fleet queue, even
/// with Alpha first in sort order and free; it waits for Bravo.
#[tokio::test]
async fn fleet_queue_skips_printers_a_slice_was_not_made_for() {
    let r = rig(None).await;
    let for_bravo = FileMeta {
        sliced_for: Some(foreman_core::domain::SlicedFor {
            printer_id: 2,
            printer_name: "Bravo".into(),
            machine: "Voron 0.1 0.4 nozzle".into(),
            nozzle: Some(0.4),
            also_fits: vec![],
            sources: vec![],
            copies: vec![],
            process: None,
            overrides: Default::default(),
            swatch_spool: None,
            slots: Vec::new(),
        }),
        ..file("PLA", "#FFFFFF")
    };
    r.file(10, for_bravo);
    r.env.set_state(2, PrinterState::Printing);
    let item = r.add(10, None).await;
    assert_eq!(r.tick().await, 0, "Alpha is free but the file is Bravo's");
    assert_eq!(r.status_of(item).await, QueueStatus::Waiting);
    r.env.set_state(2, PrinterState::Idle);
    assert_eq!(r.tick().await, 1);
    assert_eq!(r.lane_of(item).await, Some(2));
}

// ---------------------------------------------------------------------------
// Job engine (3.6)
// ---------------------------------------------------------------------------

mod jobs {
    use super::*;
    use crate::job_engine;
    use foreman_core::{
        domain::{Job, JobEnd, JobOutcome, UpdatePrinter, UsageReporter},
        events::PrintEnd,
    };

    /// A PLA file: 12.5 g / 4000 mm on tool 0, preset names spool #7.
    fn spool_file() -> FileMeta {
        FileMeta {
            format: "gcode".into(),
            parse_status: "ok".into(),
            tools: vec![ToolUsage {
                index: 0,
                material: Some("PLA".into()),
                colour: Some("#FFFFFF".into()),
                grams: Some(12.5),
                mm: Some(4000.0),
                spool_id: Some(7),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn st(state: PrinterState, end: Option<PrintEnd>) -> PrinterStatus {
        PrinterStatus {
            state,
            print_end: end,
            filename: Some("file10.gcode".into()),
            ..Default::default()
        }
    }

    impl Rig {
        async fn push(&self, pid: i64, s: PrinterStatus) -> bool {
            self.env.lock().status.insert(pid, s.clone());
            self.sched.on_status(pid, &s).await
        }
        /// From now on `start` makes the mock printer report printing immediately.
        fn printing_on_start(&self) {
            *self
                .env
                .report_on_start
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(self.sched.clone());
        }
        async fn jobs(&self) -> Vec<Job> {
            repo::job::list(
                &self.pool,
                &repo::job::JobFilter {
                    limit: 100,
                    ..Default::default()
                },
            )
            .await
            .expect("jobs")
            .0
        }
        fn deductions(&self) -> Vec<(i64, f64)> {
            self.env.lock().deductions.clone()
        }
        /// Queue spool_file on Alpha and dispatch it (Bravo offline).
        async fn start_one(&self) -> i64 {
            self.file(10, spool_file());
            self.env.set_state(2, PrinterState::Offline);
            let id = self.add(10, Some(1)).await;
            assert_eq!(self.tick().await, 1);
            id
        }
    }

    /// PrusaLink stores `file10.gcode` as `FILE10~1.GCO`: the print starts by the
    /// stored path, the job shows the Library name.
    #[tokio::test]
    async fn starts_by_the_stored_path_and_shows_the_name() {
        let r = rig(None).await;
        r.env.lock().short_names = true;
        r.start_one().await;
        assert_eq!(r.env.starts(), vec![(1, "FILE10~1.GCO".to_owned())]);
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].file_name, "file10.gcode");
    }

    #[tokio::test]
    async fn mock_print_start_to_finish_writes_job_deducts_once_raises_plate_item() {
        let r = rig(None).await;
        let item = r.start_one().await;
        // The job opens when Foreman sends the start command.
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 1);
        let j = &jobs[0];
        assert_eq!(j.end, JobEnd::Running);
        assert_eq!(
            (j.printer_id, j.file_id, j.queue_item_id),
            (Some(1), Some(10), Some(item))
        );
        assert_eq!(j.file_name, "file10.gcode");
        assert_eq!(j.grams_planned, Some(12.5));
        assert_eq!(j.usage_reporter, "foreman");
        assert_eq!(j.tools[0].spool_id, Some(7));

        // Printer reports printing: still one job.
        r.push(1, st(PrinterState::Printing, None)).await;
        assert_eq!(r.jobs().await.len(), 1);

        // Klipper "complete".
        assert!(
            r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
                .await
        );
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Complete);
        assert_eq!(j.outcome, None, "a clean finish waits for a rating");
        assert!(j.ended_at.is_some() && j.duration_secs.is_some());
        assert_eq!(j.grams_used, Some(12.5));
        assert_eq!(j.grams_deducted, 12.5);
        assert_eq!(r.deductions(), vec![(7, 12.5)]);
        assert_eq!(r.status_of(item).await, QueueStatus::Done);

        // Plate gate + Attention linked to the job.
        assert!(!r.plate(1).await);
        let att = repo::attention::get_active_by_printer_kind(&r.pool, 1, PLATE_ATTENTION)
            .await
            .expect("q")
            .expect("plate item");
        assert_eq!(att.job_id, Some(j.id));
        assert!(att.title.contains("print finished"), "{}", att.title);

        // Repeats never deduct again: the same end event, and a direct retry.
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let again = repo::job::get(&r.pool, j.id).await.expect("job");
        let report = crate::usage_engine::report_from_row(&again);
        crate::usage_engine::settle_job(
            &r.pool,
            r.env.as_ref(),
            &again,
            again.tools.clone(),
            &report,
        )
        .await
        .expect("retry");
        assert_eq!(r.deductions().len(), 1);
        // A crash between "claimed" and "done" (state left pending) and a restart that
        // settles the job again: the ledger rows are keyed, so nothing is deducted twice.
        sqlx::query("UPDATE job SET deduct_state = 'pending' WHERE id = ?")
            .bind(j.id)
            .execute(&r.pool)
            .await
            .expect("simulate a crash");
        crate::usage_engine::recover(&r.pool, r.env.as_ref()).await;
        assert_eq!(r.deductions().len(), 1, "exactly once across a restart");
        assert_eq!(
            repo::job::deduct_state(&r.pool, j.id).await.expect("state"),
            "done"
        );
        assert_eq!(r.jobs().await.len(), 1);

        // Rating from the Attention item.
        let rated = repo::job::set_outcome(&r.pool, j.id, JobOutcome::Good, None, None)
            .await
            .expect("rate");
        assert_eq!(rated.outcome, Some(JobOutcome::Good));
    }

    /// A printer that reports "printing" the instant the start command lands must
    /// still produce exactly one job (start path and status path race).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn printing_reported_at_once_on_start_opens_one_job() {
        let r = rig(None).await;
        r.printing_on_start();
        r.start_one().await;
        // Let the spawned status report finish.
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        let jobs = r.jobs().await;
        for j in &jobs {
            eprintln!(
                "ROW id={} printer={:?} file_id={:?} file={} q={:?} end={:?}",
                j.id, j.printer_id, j.file_id, j.file_name, j.queue_item_id, j.end
            );
        }
        assert_eq!(jobs.len(), 1, "one print, one job");
    }

    /// The same race 20 times on fresh databases: 20 jobs in total, never more.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn twenty_start_races_make_twenty_jobs() {
        let mut total = 0;
        for _ in 0..20 {
            let r = rig(None).await;
            r.printing_on_start();
            r.start_one().await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            let n = r.jobs().await.len();
            assert_eq!(n, 1, "one print, one job");
            total += n;
        }
        eprintln!("RACE_TOTAL jobs={total} runs=20");
        assert_eq!(total, 20);
    }

    /// The status path wins the race (print seen before Foreman's start returns):
    /// the start path attaches the Library file, plan and queue item to that job.
    #[tokio::test]
    async fn start_arriving_second_attaches_to_the_status_opened_job() {
        let r = rig(None).await;
        r.file(10, spool_file());
        r.env.set_state(2, PrinterState::Offline);
        let item = r.add(10, Some(1)).await;
        let mut s = st(PrinterState::Printing, None);
        s.filename = Some("file10.gcode".into());
        r.push(1, s).await;
        let before = r.jobs().await;
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].file_id, None);
        r.sched.job_sent(1, 10, "file10.gcode").await;
        let after = r.jobs().await;
        assert_eq!(after.len(), 1, "attached, not a second job");
        assert_eq!(after[0].id, before[0].id);
        assert_eq!(after[0].file_id, Some(10));
        assert_eq!(after[0].grams_planned, Some(12.5));
        assert_eq!(after[0].tools[0].spool_id, Some(7));
        let _ = item;
    }

    /// "Print without a spool": the job names no spool, nobody reports usage, and
    /// nothing is deducted when it ends, although the file names spool 7.
    #[tokio::test]
    async fn print_sent_without_a_spool_is_untracked() {
        let r = rig(None).await;
        r.file(10, spool_file());
        r.env.set_state(2, PrinterState::Offline);
        r.sched.expect_start(1, vec![], true).await;
        r.sched.job_sent(1, 10, "file10.gcode").await;
        let j = &r.jobs().await[0];
        assert_eq!(j.file_id, Some(10));
        assert_eq!(j.grams_planned, Some(12.5), "grams kept for history");
        assert!(
            j.tools.iter().all(|t| t.spool_id.is_none()),
            "{:?}",
            j.tools
        );
        assert_eq!(j.usage_reporter, "none");
        let mut s = st(PrinterState::Printing, None);
        s.progress = Some(0.6);
        r.push(1, s).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.jobs().await[0].end, JobEnd::Complete);
        assert!(r.deductions().is_empty(), "{:?}", r.deductions());
        // The next print is tracked again.
        r.sched.expect_start(1, vec![], false).await;
        r.sched.job_sent(1, 10, "file10.gcode").await;
        let jobs = r.jobs().await;
        let next = jobs
            .iter()
            .find(|j| j.end == JobEnd::Running)
            .expect("next job");
        assert_eq!(next.tools[0].spool_id, Some(7));
    }

    /// Two printers printing at once: one job each.
    #[tokio::test]
    async fn two_printers_printing_at_once_get_one_job_each() {
        let r = rig(None).await;
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(2, st(PrinterState::Printing, None)).await;
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 2);
        let mut ps: Vec<_> = jobs.iter().filter_map(|j| j.printer_id).collect();
        ps.sort();
        assert_eq!(ps, vec![1, 2]);
        assert!(jobs.iter().all(|j| j.end == JobEnd::Running));
    }

    /// A print seen on LAN, then (LAN lost) on the Bambu Cloud path, then on LAN again:
    /// the path switch goes printing → offline → printing, and stays one job.
    #[tokio::test]
    async fn print_seen_over_lan_then_cloud_then_lan_is_one_job() {
        let r = rig(None).await;
        r.env.set_state(2, PrinterState::Offline);
        r.push(1, st(PrinterState::Printing, None)).await; // LAN
        r.push(1, st(PrinterState::Offline, None)).await; // LAN driver lost the printer
        r.push(1, st(PrinterState::Printing, None)).await; // cloud path took over
        r.push(1, st(PrinterState::Printing, None)).await; // back on LAN (no offline gap)
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 1, "one job across the path switches");
        assert_eq!(jobs[0].end, JobEnd::Running);
    }

    /// A job finishes and a new print starts on the same printer: a second job.
    #[tokio::test]
    async fn finished_job_then_new_print_opens_a_new_job() {
        let r = rig(None).await;
        r.env.set_state(2, PrinterState::Offline);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        r.push(1, st(PrinterState::Printing, None)).await;
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 2);
        assert_eq!(
            jobs.iter().filter(|j| j.end == JobEnd::Running).count(),
            1,
            "only the new one is open"
        );
        assert_eq!(jobs.iter().filter(|j| j.end == JobEnd::Complete).count(), 1);
    }

    #[tokio::test]
    async fn tracking_off_records_grams_with_no_spool_and_deducts_nothing() {
        let r = rig(None).await;
        r.env.lock().mode = FilamentMode::Off;
        r.start_one().await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_reporter, job_engine::NO_REPORTER);
        assert_eq!(j.tools[0].spool_id, None, "the preset's spool is ignored");
        assert_eq!(j.grams_planned, Some(12.5));
        r.push(1, st(PrinterState::Printing, None)).await;
        assert!(
            r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
                .await
        );
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Complete);
        assert_eq!(j.grams_used, Some(12.5), "history keeps the file's grams");
        assert_eq!(j.grams_deducted, 0.0);
        assert!(r.deductions().is_empty());
        assert_eq!(
            repo::job::deduct_state(&r.pool, j.id).await.expect("state"),
            "skipped"
        );
    }

    /// Print `name` from the printer's side (a sliced file sent to it) and end it.
    async fn print_named(r: &Rig, name: &str, end: PrintEnd) -> Job {
        let named = |state, end| PrinterStatus {
            filename: Some(name.to_owned()),
            ..st(state, end)
        };
        r.push(1, named(PrinterState::Printing, None)).await;
        assert!(
            r.env.lock().swatches.is_empty(),
            "nothing is marked while printing"
        );
        r.push(1, named(PrinterState::Idle, Some(end))).await;
        // A repeated end event.
        r.push(1, named(PrinterState::Idle, Some(end))).await;
        r.jobs().await.remove(0)
    }

    const SWATCH_GCODE: &str = "swatch-fil12-polymaker-pla-teal_PLA_14m.gcode";

    #[tokio::test]
    async fn finished_swatch_job_marks_its_filament_once() {
        let r = rig(None).await;
        let j = print_named(&r, SWATCH_GCODE, PrintEnd::Complete).await;
        assert_eq!(j.swatch_filament_id, Some(12));
        assert_eq!(r.env.lock().swatches, [12]);
    }

    #[tokio::test]
    async fn cancelled_or_failed_swatch_job_marks_nothing() {
        for end in [PrintEnd::Cancelled, PrintEnd::Error] {
            let r = rig(None).await;
            let j = print_named(&r, SWATCH_GCODE, end).await;
            assert_eq!(j.swatch_filament_id, Some(12), "{end:?}");
            assert!(r.env.lock().swatches.is_empty(), "{end:?}");
        }
    }

    /// Print Library file 10, holding swatches of 12, 7 and 3, and end it.
    async fn print_plate(end: PrintEnd) -> Vec<i64> {
        let r = rig(None).await;
        r.env.lock().in_file.insert(10, vec![3, 7, 12]);
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        assert!(r.env.lock().swatches.is_empty(), "not while printing");
        r.push(1, st(PrinterState::Idle, Some(end))).await;
        r.push(1, st(PrinterState::Idle, Some(end))).await;
        let marked = r.env.lock().swatches.clone();
        marked
    }

    #[tokio::test]
    async fn finished_plate_marks_every_swatch_on_it_once() {
        assert_eq!(print_plate(PrintEnd::Complete).await, [3, 7, 12]);
    }

    #[tokio::test]
    async fn cancelled_or_failed_plate_marks_none() {
        for end in [PrintEnd::Cancelled, PrintEnd::Error] {
            assert!(print_plate(end).await.is_empty(), "{end:?}");
        }
    }

    #[tokio::test]
    async fn normal_job_never_marks_a_swatch() {
        for name in [
            "benchy_PLA_1h.gcode",
            "swatch-2-colour-test.gcode",
            "swatch-polymaker-pla-teal.gcode",
        ] {
            let r = rig(None).await;
            let j = print_named(&r, name, PrintEnd::Complete).await;
            assert_eq!(j.swatch_filament_id, None, "{name}");
            assert!(r.env.lock().swatches.is_empty(), "{name}");
        }
    }

    #[tokio::test]
    async fn job_events_are_broadcast() {
        let mut r = rig(None).await;
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let mut kinds = Vec::new();
        while let Ok(ev) = r.rx.try_recv() {
            if let ServerEvent::Job { payload, .. } = ev {
                kinds.push(payload["kind"].as_str().unwrap_or("").to_owned());
            }
        }
        assert_eq!(kinds, ["started", "ended"]);
    }

    #[tokio::test]
    async fn cancel_is_not_a_clean_finish() {
        let r = rig(None).await;
        let item = r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        // Klipper "cancelled" at 40 %: 1600 of 4000 mm extruded.
        let mut s = st(PrinterState::Idle, Some(PrintEnd::Cancelled));
        s.filament_used_mm = Some(1600.0);
        s.progress = Some(0.9); // mm wins over progress when both are known
        r.push(1, s).await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Cancelled);
        assert_eq!(j.outcome, Some(JobOutcome::Cancelled));
        assert_eq!(j.grams_used, Some(5.0));
        assert_eq!(r.deductions(), vec![(7, 5.0)]);
        assert_eq!(r.status_of(item).await, QueueStatus::Cancelled);
        let att = repo::attention::get_active_by_printer_kind(&r.pool, 1, PLATE_ATTENTION)
            .await
            .expect("q")
            .expect("plate item");
        assert!(att.title.contains("cancelled"), "{}", att.title);
    }

    #[tokio::test]
    async fn error_is_failed_with_the_printer_message() {
        let r = rig(None).await;
        let item = r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        let mut s = st(PrinterState::Error, Some(PrintEnd::Error));
        s.print_message = Some("Heater extruder not heating at expected rate".into());
        s.progress = Some(0.2);
        r.push(1, s).await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Error);
        assert_eq!(j.outcome, Some(JobOutcome::Failed));
        assert_eq!(
            j.error.as_deref(),
            Some("Heater extruder not heating at expected rate")
        );
        assert_eq!(j.grams_used, Some(2.5));
        assert_eq!(r.deductions(), vec![(7, 2.5)]);
        assert_eq!(r.status_of(item).await, QueueStatus::Failed);
    }

    #[tokio::test]
    async fn bambu_style_failed_without_hms_is_idle_but_still_an_error_end() {
        // Bambu FAILED with no HMS codes maps to Idle; print_end says Error.
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Error)))
            .await;
        assert_eq!(r.jobs().await[0].outcome, Some(JobOutcome::Failed));
    }

    async fn make_octoprint(r: &Rig, pid: i64, link: foreman_core::host_spool::HostSpoolLink) {
        sqlx::query("UPDATE printer SET firmware = 'octoprint' WHERE id = ?")
            .bind(pid)
            .execute(&r.pool)
            .await
            .expect("octoprint");
        r.env.lock().host.insert(
            pid,
            foreman_core::host_spool::HostSpoolState {
                link,
                legacy: vec![],
            },
        );
    }

    fn progress(p: f64) -> PrinterStatus {
        PrinterStatus {
            progress: Some(p),
            tool_estimates_mm: vec![4100.0],
            ..st(PrinterState::Printing, None)
        }
    }

    /// OctoPrint-Spoolman reports to this Foreman: the job records it, Foreman never
    /// deducts, and the evidence (estimate, progress, confirmed end) is kept.
    #[tokio::test]
    async fn octoprint_plugin_reports_and_foreman_never_deducts() {
        use foreman_core::domain::OutcomeConfirmed;
        let r = rig(None).await;
        make_octoprint(&r, 1, foreman_core::host_spool::HostSpoolLink::Foreman).await;
        r.start_one().await;
        r.push(1, progress(0.1)).await;
        r.push(1, progress(0.4)).await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_reporter, job_engine::OCTOPRINT_REPORTER);
        assert_eq!(j.usage_source.as_deref(), Some("host_live"));
        assert_eq!(j.progress_confirmed, Some(0.4));
        assert_eq!(j.tools[0].mm_estimate, Some(4100.0));
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Complete);
        assert_eq!(j.grams_deducted, 0.0);
        assert!(
            r.deductions().is_empty(),
            "exactly once: OctoPrint reported"
        );
        assert_eq!(j.outcome_confirmed, Some(OutcomeConfirmed::Finished));
        assert_eq!(
            repo::job::deduct_state(&r.pool, j.id).await.expect("state"),
            "skipped"
        );
    }

    /// No plugin (or one pointed at another Spoolman): Foreman deducts the estimate
    /// × progress; an end OctoPrint never reported is recorded as unknown.
    #[tokio::test]
    async fn octoprint_without_plugin_foreman_deducts() {
        use foreman_core::domain::OutcomeConfirmed;
        for link in [
            foreman_core::host_spool::HostSpoolLink::NoPlugin,
            foreman_core::host_spool::HostSpoolLink::Elsewhere {
                url: "http://10.0.0.9:7912".into(),
            },
        ] {
            let r = rig(None).await;
            make_octoprint(&r, 1, link).await;
            r.start_one().await;
            r.push(1, progress(0.5)).await;
            let j = &r.jobs().await[0];
            assert_eq!(j.usage_reporter, "foreman");
            assert_eq!(j.usage_source.as_deref(), Some("foreman_progress"));
            // The driver gave up waiting for the end event and guessed "cancelled".
            r.push(
                1,
                PrinterStatus {
                    progress: Some(0.5),
                    print_end_guessed: true,
                    ..st(PrinterState::Idle, Some(PrintEnd::Cancelled))
                },
            )
            .await;
            let j = &r.jobs().await[0];
            assert_eq!(j.end, JobEnd::Cancelled);
            // An end nobody confirmed: from the last confirmed progress (50 % of
            // 12.5 g) up to the whole estimate; the best guess is the middle.
            assert_eq!(j.grams_deducted, 9.38);
            // 6.25 g live at 50 %, then the 3.13 g the closing row adds.
            assert_eq!(r.deductions(), vec![(7, 6.25), (7, 3.13)]);
            assert_eq!(j.outcome_confirmed, Some(OutcomeConfirmed::Unknown));
            assert_eq!(j.progress_confirmed, Some(0.5));
            let rows = repo::usage_ledger::for_job(&r.pool, j.id)
                .await
                .expect("ledger");
            let sum = |f: fn(&repo::usage_ledger::LedgerRow) -> f64| {
                (rows.iter().map(f).sum::<f64>() * 100.0).round() / 100.0
            };
            assert_eq!(
                (
                    sum(|r| r.range.best),
                    sum(|r| r.range.min),
                    sum(|r| r.range.max)
                ),
                (9.38, 6.25, 12.5),
                "the ledger holds the range, not just the best guess"
            );
        }
    }

    // ---- files that give only a length ----

    /// Print `meta` on Alpha to half way, then finish: the grams deducted and planned.
    async fn print_length_only(meta: FileMeta, per_mm: Option<f64>) -> (Vec<(i64, f64)>, Job) {
        let r = rig(None).await;
        if let Some(v) = per_mm {
            r.env.lock().per_mm.insert(7, v);
        }
        r.file(10, meta);
        r.env.set_state(2, PrinterState::Offline);
        r.add(10, Some(1)).await;
        assert_eq!(r.tick().await, 1);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, progress(0.5)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        (r.deductions(), r.jobs().await.remove(0))
    }

    fn length_only_file() -> FileMeta {
        let mut m = spool_file();
        m.tools[0].grams = None;
        m
    }

    #[tokio::test]
    async fn length_only_file_is_weighed_as_the_spools_filament() {
        let (deducted, j) = print_length_only(length_only_file(), Some(0.004)).await;
        assert_eq!(j.grams_planned, Some(16.0));
        assert_eq!(j.grams_used, Some(16.0));
        assert_eq!(j.grams_deducted, 16.0);
        assert_eq!(deducted, vec![(7, 8.0), (7, 8.0)]);
    }

    #[tokio::test]
    async fn length_only_file_without_a_spool_density_uses_the_materials() {
        let (deducted, j) = print_length_only(length_only_file(), None).await;
        let g = (job_engine::grams_from_mm(4000.0, Some("PLA")) * 100.0).round() / 100.0;
        assert_eq!(j.grams_planned, Some(g));
        assert_eq!(j.grams_deducted, g);
        let total: f64 = deducted.iter().map(|d| d.1).sum();
        assert_eq!((total * 100.0).round() / 100.0, g);
    }

    #[tokio::test]
    async fn file_with_grams_ignores_the_spool_density() {
        let (deducted, j) = print_length_only(spool_file(), Some(0.004)).await;
        assert_eq!(j.grams_planned, Some(12.5));
        assert_eq!(j.grams_deducted, 12.5);
        assert_eq!(deducted, vec![(7, 6.25), (7, 6.25)]);
    }

    // ---- the filament engine (doc 11): live steps, ledger, outside prints ----

    fn rows_sum(rows: &[repo::usage_ledger::LedgerRow]) -> (f64, f64, f64) {
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        (
            r2(rows.iter().map(|r| r.range.best).sum()),
            r2(rows.iter().map(|r| r.range.min).sum()),
            r2(rows.iter().map(|r| r.range.max).sum()),
        )
    }

    /// Foreman reports: it deducts live as progress moves (1 g or 1 %), duplicates of a
    /// progress event change nothing, and the close brings the total to the estimate.
    #[tokio::test]
    async fn live_steps_then_the_close_deduct_the_estimate_exactly() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, progress(0.10)).await; // 1.25 g: first step
        r.push(1, progress(0.15)).await; // 1.88 g: under a gram further
        r.push(1, progress(0.30)).await; // 3.75 g
        r.push(1, progress(0.30)).await; // duplicate event
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("foreman_progress"));
        assert_eq!(
            r.deductions(),
            vec![(7, 1.25), (7, 2.5)],
            "live, in steps; the duplicate and the small move deducted nothing"
        );
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.grams_deducted, 12.5);
        let total: f64 = r.deductions().iter().map(|d| d.1).sum();
        assert!((total - 12.5).abs() < 1e-9, "deducted {total}");
        // The ledger holds the finished range: the estimate ± the slicer's 5 %.
        let rows = repo::usage_ledger::for_job(&r.pool, j.id)
            .await
            .expect("rows");
        assert_eq!(rows_sum(&rows), (12.5, 11.88, 13.13));
        assert_eq!(rows.len(), 2, "one live row, one closing row");
        assert!(rows
            .iter()
            .all(|r| (r.applied_best - r.range.best).abs() < 1e-9));
    }

    /// Cancelled at a confirmed 40 %: estimate × (p ± 10 points), not the whole file.
    #[tokio::test]
    async fn a_cancel_at_a_confirmed_progress_deducts_that_share_with_its_range() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, progress(0.40)).await;
        r.push(
            1,
            PrinterStatus {
                progress: Some(0.40),
                ..st(PrinterState::Idle, Some(PrintEnd::Cancelled))
            },
        )
        .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Cancelled);
        assert_eq!(j.grams_deducted, 5.0, "12.5 g × 40 %");
        let rows = repo::usage_ledger::for_job(&r.pool, j.id)
            .await
            .expect("rows");
        assert_eq!(rows_sum(&rows), (5.0, 3.75, 6.25));
    }

    /// Klipper: `progress` is time. The filament follows the tool's own share of the
    /// G-code instead, live and when the print is cancelled.
    #[tokio::test]
    async fn filament_follows_the_tools_share_not_the_time() {
        let r = rig(None).await;
        r.start_one().await;
        let at = |state, end| PrinterStatus {
            progress: Some(0.60),
            tool_progress: vec![0.20],
            ..st(state, end)
        };
        r.push(1, at(PrinterState::Printing, None)).await;
        assert_eq!(r.deductions(), vec![(7, 2.5)], "12.5 g × 20 %");
        r.push(1, at(PrinterState::Idle, Some(PrintEnd::Cancelled)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!((j.grams_used, j.grams_deducted), (Some(2.5), 2.5));
        assert_eq!(j.progress_confirmed, Some(0.60));
    }

    /// Moonraker reporting to another Spoolman than Foreman's: Foreman counts the
    /// estimate and asks the owner to point it at Foreman.
    #[tokio::test]
    async fn moonraker_pointed_at_another_spoolman_is_counted_and_flagged() {
        let r = rig(None).await;
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(true),
                spoolman_url: Some("http://10.0.0.9:7912".into()),
                ..Default::default()
            },
        );
        r.start_one().await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("foreman_progress"));
        assert_eq!(j.usage_reporter, "foreman");
        let item = repo::attention::get_active_by_printer_kind(
            &r.pool,
            1,
            crate::usage_engine::KIND_POINT_AT_FOREMAN,
        )
        .await
        .expect("q")
        .expect("point-it-at-Foreman item");
        assert!(item.title.contains("10.0.0.9"), "{}", item.title);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.deductions(), vec![(7, 12.5)]);
    }

    /// host_live: nothing from Foreman, however progress moves; a `/use` call on the
    /// Spoolman API is a measured row with the small error, applied already.
    #[tokio::test]
    async fn host_live_never_deducts_and_use_calls_are_measured_rows() {
        let r = rig(None).await;
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(true),
                spoolman_spool_id: Some(7),
                ..Default::default()
            },
        );
        r.start_one().await;
        r.push(1, progress(0.5)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("host_live"));
        assert!(r.deductions().is_empty());
        assert!(repo::usage_ledger::for_job(&r.pool, j.id)
            .await
            .expect("rows")
            .is_empty());
        // Moonraker's own /use call: 80 g on spool 7.
        crate::usage_engine::record_use(&r.pool, 7, 10.0, 90.0)
            .await
            .expect("use");
        let rows = repo::usage_ledger::for_spool(&r.pool, 7, 10)
            .await
            .expect("rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, repo::usage_ledger::LedgerKind::Measured);
        assert_eq!(rows_sum(&rows), (80.0, 79.2, 80.8));
        assert_eq!(rows[0].applied_best, 80.0, "already in Spoolman");
        assert!(repo::usage_ledger::pending(&r.pool)
            .await
            .expect("pending")
            .is_empty());
    }

    /// A print started on the printer: the job is recorded, nothing is deducted and an
    /// Attention item asks which spool and how much; the answer deducts once.
    #[tokio::test]
    async fn a_print_started_outside_foreman_asks_which_spool_and_deducts_on_the_answer() {
        let r = rig(None).await;
        r.push(1, progress(0.2)).await;
        let j = r.jobs().await.remove(0);
        assert_eq!(j.file_id, None);
        let kind = format!("{}:{}", crate::usage_engine::KIND_ATTRIBUTE, j.id);
        let item = repo::attention::get_active_by_printer_kind(&r.pool, 1, &kind)
            .await
            .expect("q")
            .expect("which-spool item");
        assert!(item.title.contains("which spool"), "{}", item.title);
        assert_eq!(item.job_id, Some(j.id));
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert!(r.deductions().is_empty(), "nothing deducted on its own");
        let (tx, _rx) = broadcast::channel(8);
        for _ in 0..2 {
            crate::usage_engine::attribute(&r.pool, r.env.as_ref(), &tx, j.id, 7, 20.0)
                .await
                .expect("attribute");
        }
        assert_eq!(
            r.deductions(),
            vec![(7, 20.0)],
            "once, however often it is sent"
        );
        assert!(
            repo::attention::get_active_by_printer_kind(&r.pool, 1, &kind)
                .await
                .expect("q")
                .is_none()
        );
        let rows = repo::usage_ledger::for_job(&r.pool, j.id)
            .await
            .expect("rows");
        assert_eq!(rows_sum(&rows), (20.0, 18.0, 22.0), "rough: ±10 %");
    }

    /// Bambu: each tool draws from the spool of the slot its start command named (the
    /// stored mapping), whatever the matcher would pick; a partial print takes the
    /// partial share from each, a full print the whole.
    #[tokio::test]
    async fn bambu_deducts_per_tray_from_the_stored_mapping() {
        use foreman_core::{
            domain::{JobEnd, JobTool, OutcomeConfirmed},
            usage::EndFacts,
        };
        async fn run(r: &Rig, end: JobEnd, confirmed: OutcomeConfirmed, progress: Option<f64>) {
            let tool = |index: u32, slot: u32, spool: Option<i64>, grams: f64| JobTool {
                index,
                material: Some("PLA".into()),
                grams_planned: Some(grams),
                spool_id: spool,
                slot: Some(slot),
                ..Default::default()
            };
            // Filament 0 → slot 3 (a manual pick), filament 1 → slot 1; filament 2 has
            // no spool assigned to its slot.
            let (job, _) = repo::job::open_exclusive(
                &r.pool,
                &repo::job::NewJob {
                    printer_id: 1,
                    printer_name: "A1".into(),
                    file_id: Some(5),
                    file_name: "multi.3mf".into(),
                    queue_item_id: None,
                    usage_reporter: "foreman".into(),
                    tools: vec![
                        tool(0, 3, Some(13), 10.0),
                        tool(1, 1, Some(11), 20.0),
                        tool(2, 2, None, 5.0),
                    ],
                    thumb_url: None,
                    swatch_filament_id: None,
                    usage_source: Some("foreman_progress".into()),
                },
            )
            .await
            .expect("job");
            let report = crate::usage_engine::EndReport {
                facts: Some(EndFacts {
                    usage: foreman_core::host_spool::FilamentUsage::ForemanProgress,
                    end,
                    confirmed,
                    progress,
                    last_progress: progress,
                    measured_grams: None,
                }),
                ..Default::default()
            };
            crate::usage_engine::settle_job(
                &r.pool,
                r.env.as_ref(),
                &job,
                job.tools.clone(),
                &report,
            )
            .await
            .expect("settle");
        }
        let full = rig(None).await;
        run(
            &full,
            JobEnd::Complete,
            OutcomeConfirmed::Finished,
            Some(1.0),
        )
        .await;
        assert_eq!(full.deductions(), vec![(13, 10.0), (11, 20.0)]);
        let part = rig(None).await;
        run(
            &part,
            JobEnd::Cancelled,
            OutcomeConfirmed::Failed,
            Some(0.5),
        )
        .await;
        assert_eq!(
            part.deductions(),
            vec![(13, 5.0), (11, 10.0)],
            "half of each, to the spool of its own slot; the spool-less slot takes nothing"
        );
    }

    /// Marlin streamed by Foreman: the job records `foreman_stream`; a stream cut off
    /// by a lost link closes as failed at the last acknowledged line, and the grams
    /// deducted are what was counted, not estimate × progress.
    #[tokio::test]
    async fn marlin_stream_deducts_what_was_counted() {
        use foreman_core::domain::OutcomeConfirmed;
        let r = rig(None).await;
        sqlx::query("UPDATE printer SET firmware = 'marlin_tcp' WHERE id = 1")
            .execute(&r.pool)
            .await
            .expect("marlin");
        r.start_one().await;
        let streaming = |p: f64, mm: f64| PrinterStatus {
            progress: Some(p),
            streamed_by_foreman: true,
            tool_used_mm: vec![mm],
            ..st(PrinterState::Printing, None)
        };
        r.push(1, streaming(0.1, 300.0)).await;
        r.push(1, streaming(0.4, 1000.0)).await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_reporter, "foreman");
        assert_eq!(j.usage_source.as_deref(), Some("foreman_stream"));
        // The link dropped: idle with an error end, progress at the last ack.
        r.push(
            1,
            PrinterStatus {
                progress: Some(0.4),
                tool_used_mm: vec![1000.0],
                print_message: Some("Connection to the printer lost at line 40 of 100".into()),
                ..st(PrinterState::Idle, Some(PrintEnd::Error))
            },
        )
        .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Error);
        assert_eq!(j.outcome, Some(JobOutcome::Failed));
        assert_eq!(j.outcome_confirmed, Some(OutcomeConfirmed::Failed));
        assert_eq!(j.progress_confirmed, Some(0.4));
        // 1000 mm of 1.75 mm PLA = 2.98 g (estimate × progress would be 5.0 g).
        let g = (job_engine::grams_from_mm(1000.0, Some("PLA")) * 100.0).round() / 100.0;
        assert_eq!(j.grams_deducted, g);
        assert_eq!(r.deductions(), vec![(7, g)]);
    }

    #[tokio::test]
    async fn restart_mid_print_deducts_once() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;

        // Server restarts while printing: a fresh scheduler on the same DB.
        let (tx, _) = broadcast::channel(64);
        let s2 = Scheduler::new(r.pool.clone(), Arc::new(tx), r.env.clone());
        let printing = st(PrinterState::Printing, None);
        s2.on_status(1, &printing).await;
        assert_eq!(r.jobs().await.len(), 1, "re-attaches, no second job");
        s2.on_status(1, &st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.deductions(), vec![(7, 12.5)]);

        // Another restart after the end: the stale "complete" state is not a new end.
        let (tx, _) = broadcast::channel(64);
        let s3 = Scheduler::new(r.pool.clone(), Arc::new(tx), r.env.clone());
        s3.on_status(1, &st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.deductions().len(), 1);
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].end, JobEnd::Complete);
    }

    #[tokio::test]
    async fn print_that_ended_while_foreman_was_down_is_closed_once() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        // Down; the print finishes; Foreman starts and first sees "complete".
        let (tx, _) = broadcast::channel(64);
        let s2 = Scheduler::new(r.pool.clone(), Arc::new(tx), r.env.clone());
        s2.on_status(1, &st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.end, JobEnd::Complete);
        assert_eq!(r.deductions(), vec![(7, 12.5)]);
        assert!(
            repo::attention::get_active_by_printer_kind(&r.pool, 1, PLATE_ATTENTION)
                .await
                .expect("q")
                .is_some()
        );
        // Back from offline later: no second end.
        s2.on_status(1, &st(PrinterState::Offline, None)).await;
        s2.on_status(1, &st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.deductions().len(), 1);
    }

    /// 5.2: a two-colour file (AMS slots 0 and 1) on a Moonraker printer whose
    /// [spoolman] link is live: Foreman deducts each slot from its own spool, and
    /// Moonraker's single active spool is released instead of reporting.
    #[tokio::test]
    async fn multi_slot_job_is_deducted_per_slot_never_by_moonraker() {
        use foreman_core::domain::{FilamentSlot, SlotKind};
        let r = rig(None).await;
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(true),
                spoolman_spool_id: Some(42),
                ..Default::default()
            },
        );
        let slot = |i: u32, g: f64, spool: i64| FilamentSlot {
            index: i,
            tool: i,
            label: format!("AMS {}", i + 1),
            material: Some("PLA".into()),
            grams: Some(g),
            spool_id: Some(spool),
            ..Default::default()
        };
        let mut f = spool_file();
        f.slot_kind = SlotKind::Ams;
        f.slots = vec![slot(0, 11.71, 7), slot(1, 11.56, 8)];
        r.file(10, f);
        r.env.set_state(2, PrinterState::Offline);
        r.add(10, Some(1)).await;
        assert_eq!(r.tick().await, 1);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_reporter, "foreman", "never the Moonraker path");
        assert_eq!(j.tools.len(), 2);
        assert_eq!(
            j.tools.iter().map(|t| t.spool_id).collect::<Vec<_>>(),
            [Some(7), Some(8)],
            "Moonraker's active #42 is not pinned on a slot"
        );
        assert_eq!(r.deductions(), vec![(7, 11.71), (8, 11.56)]);
        assert_eq!(r.env.lock().released, vec![1]);

        // Settling it again (a restart, a duplicate end event) deducts nothing more.
        sqlx::query("UPDATE job SET deduct_state = 'pending' WHERE id = ?")
            .bind(j.id)
            .execute(&r.pool)
            .await
            .expect("reset");
        crate::usage_engine::recover(&r.pool, r.env.as_ref()).await;
        assert_eq!(r.deductions().len(), 2, "each tool exactly once");
    }

    #[tokio::test]
    async fn moonraker_reporter_printers_are_not_deducted_by_foreman() {
        let r = rig(None).await;
        // Alpha's Moonraker has a working [spoolman] link, active spool #42.
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(true),
                spoolman_spool_id: Some(42),
                ..Default::default()
            },
        );
        let mut f = spool_file();
        f.tools[0].spool_id = None;
        r.file(10, f);
        r.env.set_state(2, PrinterState::Offline);
        r.add(10, Some(1)).await;
        assert_eq!(r.tick().await, 1);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_reporter, "moonraker");
        assert_eq!(j.grams_used, Some(12.5), "use is still recorded for stats");
        assert_eq!(j.grams_deducted, 0.0);
        assert_eq!(
            j.tools[0].spool_id,
            Some(42),
            "Moonraker's active spool is recorded"
        );
        assert!(r.deductions().is_empty());
        assert_eq!(
            repo::job::deduct_state(&r.pool, j.id).await.expect("state"),
            "skipped"
        );

        // Forcing usage_reporter = foreman on the same printer makes Foreman deduct.
        repo::printer::update(
            &r.pool,
            1,
            UpdatePrinter {
                name: None,
                firmware: None,
                primary_url: None,
                api_key: None,
                serial_number: None,
                access_code: None,
                username: None,
                marlin: None,
                camera_url: None,
                tags: None,
                hardened_nozzle: None,
                slicer_profiles: None,
                sort_order: None,
                fail_after_checks: None,
                return_after_secs: None,
                plate_clear: Some(true),
                auto_start_from_queue: None,
                usage_reporter: Some(UsageReporter::Foreman),
                lan_developer_mode: None,
            },
        )
        .await
        .expect("update");
        r.add(10, Some(1)).await;
        assert_eq!(r.tick().await, 1);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.deductions(), vec![(42, 12.5)]);
    }

    #[tokio::test]
    async fn moonraker_without_a_spoolman_link_is_deducted_by_foreman() {
        let r = rig(None).await;
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(false),
                ..Default::default()
            },
        );
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.jobs().await[0].usage_reporter, "foreman");
        assert_eq!(r.deductions(), vec![(7, 12.5)]);
    }

    /// Moonraker is pointed at Foreman but the link is down when the print starts
    /// (Foreman just restarted). It sends its backlog on reconnect, so Foreman must not
    /// deduct too. Found on Sim: a 0.29 g print took 0.58 g.
    #[tokio::test]
    async fn moonraker_link_to_foreman_down_at_start_is_still_the_reporter() {
        let r = rig(None).await;
        r.env.lock().caps.insert(
            1,
            PrinterCapabilities {
                spoolman_connected: Some(false),
                spoolman_url: Some("http://10.0.0.5:7912".into()),
                spoolman_spool_id: Some(7),
                ..Default::default()
            },
        );
        r.start_one().await;
        r.push(1, progress(0.5)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("host_live"));
        assert!(r.deductions().is_empty());
    }

    async fn force_foreman(r: &Rig) {
        sqlx::query("UPDATE printer SET usage_reporter = 'foreman' WHERE id = 1")
            .execute(&r.pool)
            .await
            .expect("update");
        let p = repo::printer::get(&r.pool, 1).await.expect("printer");
        assert_eq!(p.usage_reporter, UsageReporter::Foreman);
    }

    fn linked_moonraker(spool: Option<i64>) -> PrinterCapabilities {
        PrinterCapabilities {
            spoolman_connected: Some(true),
            spoolman_url: Some("http://10.0.0.5:7912".into()),
            spoolman_spool_id: spool,
            ..Default::default()
        }
    }

    /// "Foreman (from the file)" on a Moonraker linked to this Foreman: Moonraker counts
    /// its active spool whatever Foreman's setting says, so the spool is taken from it
    /// for the print and given back at the end. One reporter.
    #[tokio::test]
    async fn forced_foreman_silences_a_linked_moonraker_for_the_print() {
        let r = rig(None).await;
        force_foreman(&r).await;
        r.env.lock().caps.insert(1, linked_moonraker(Some(42)));
        r.start_one().await;
        assert_eq!(
            r.env.lock().released,
            vec![1],
            "Moonraker has no spool to report"
        );
        r.push(1, st(PrinterState::Printing, None)).await;
        assert!(r.env.lock().restored.is_empty(), "not while it prints");
        // Foreman restarts mid-print: the spool to give back is not forgotten.
        let (tx, _) = broadcast::channel(64);
        let s2 = Scheduler::new(r.pool.clone(), Arc::new(tx), r.env.clone());
        s2.on_status(1, &st(PrinterState::Printing, None)).await;
        s2.on_status(1, &st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("foreman_progress"));
        assert_eq!(r.deductions(), vec![(7, 12.5)]);
        assert_eq!(r.env.lock().restored, vec![(1, 42)], "given back once");
    }

    /// Moonraker could not be silenced: then it is the reporter, and Foreman is not.
    #[tokio::test]
    async fn forced_foreman_steps_back_when_moonraker_keeps_its_spool() {
        let r = rig(None).await;
        force_foreman(&r).await;
        r.env.lock().caps.insert(1, linked_moonraker(Some(42)));
        r.env.lock().fail_release = true;
        r.start_one().await;
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        let j = &r.jobs().await[0];
        assert_eq!(j.usage_source.as_deref(), Some("host_live"));
        assert!(r.deductions().is_empty());
    }

    // ---- stale jobs: a new print never attaches to an old job ----

    fn fresh(r: &Rig) -> Arc<Scheduler> {
        let (tx, _) = broadcast::channel(64);
        Scheduler::new(r.pool.clone(), Arc::new(tx), r.env.clone())
    }

    fn named(file: &str, p: Option<f64>) -> PrinterStatus {
        PrinterStatus {
            filename: Some(file.into()),
            progress: p,
            ..st(PrinterState::Printing, None)
        }
    }

    /// The owner's job 29: the print ended while Foreman was down, and the printer's only
    /// "idle" was published before the scheduler listened. The loop itself must see it.
    #[tokio::test]
    async fn stale_job_on_an_idle_printer_is_closed_by_the_loop_as_unknown() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, progress(0.4)).await;
        r.env.lock().status.insert(
            1,
            PrinterStatus {
                state: PrinterState::Idle,
                ..Default::default()
            },
        );
        let s2 = fresh(&r);
        s2.tick().await;
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 1);
        let j = &jobs[0];
        assert_eq!(j.end, JobEnd::Error);
        assert_eq!(
            j.outcome_confirmed,
            Some(foreman_core::domain::OutcomeConfirmed::Unknown)
        );
        assert_eq!(j.outcome, None, "nobody knows: unrated, not failed");
        assert_eq!(j.duration_secs, None, "no false print hours");
        assert!(j.error.as_deref().unwrap_or("").contains("unknown"));
        // Unknown end: from the last confirmed progress to all of it (doc 11).
        let rows = repo::usage_ledger::for_job(&r.pool, j.id).await.expect("q");
        let (_, min, max) = rows_sum(&rows);
        assert!(
            (min - 5.0).abs() < 0.02 && (max - 12.5).abs() < 0.02,
            "{min}-{max}"
        );
        // And only once.
        let n = r.deductions().len();
        s2.tick().await;
        assert_eq!(r.deductions().len(), n);
    }

    /// Foreman was down; the printer now prints something else.
    #[tokio::test]
    async fn another_file_after_a_restart_closes_the_old_job_and_opens_a_new_one() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, progress(0.4)).await;
        fresh(&r)
            .on_status(1, &named("gcodes/other.gcode", Some(0.2)))
            .await;
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 2, "{jobs:?}");
        let old = jobs.iter().find(|j| j.file_id == Some(10)).expect("old");
        let new = jobs.iter().find(|j| j.file_id.is_none()).expect("new");
        assert_eq!(old.end, JobEnd::Error);
        assert_eq!(new.end, JobEnd::Running);
        assert_eq!(new.file_name, "gcodes/other.gcode");
        assert_eq!(new.queue_item_id, None, "not the old job's queue item");
    }

    /// The same file printed again while Foreman was down: the progress went back. The
    /// first status after a reconnect may not carry it yet.
    #[tokio::test]
    async fn the_same_file_started_over_is_a_new_job() {
        let r = rig(None).await;
        r.start_one().await;
        r.push(1, progress(0.6)).await;
        let s2 = fresh(&r);
        s2.on_status(1, &named("file10.gcode", None)).await;
        assert_eq!(r.jobs().await.len(), 1, "can't tell yet");
        s2.on_status(1, &named("file10.gcode", Some(0.1))).await;
        assert_eq!(r.jobs().await.len(), 2);
    }

    /// The same print is still the same print, however the printer spells its name.
    #[tokio::test]
    async fn the_same_print_after_a_restart_stays_one_job() {
        for name in [
            "/home/printer/printer_data/gcodes/file10.gcode",
            "FILE10~1.GCO",
            "File_10",
            "Metadata/plate_1.gcode",
        ] {
            let r = rig(None).await;
            r.start_one().await;
            r.push(1, progress(0.4)).await;
            let s2 = fresh(&r);
            s2.on_status(1, &named(name, Some(0.41))).await;
            s2.on_status(1, &st(PrinterState::Offline, None)).await;
            s2.on_status(1, &named(name, Some(0.5))).await;
            assert_eq!(r.jobs().await.len(), 1, "{name}");
        }
    }

    /// Foreman starts a print while an old job is still open: the old one is closed
    /// first, the new one gets its own row.
    #[tokio::test]
    async fn a_print_foreman_starts_never_takes_over_an_old_job() {
        let r = rig(None).await;
        let old = repo::job::open(
            &r.pool,
            &repo::job::NewJob {
                printer_id: 1,
                printer_name: "Alpha".into(),
                file_id: None,
                file_name: "file10.gcode".into(),
                queue_item_id: None,
                usage_reporter: "foreman".into(),
                tools: vec![],
                thumb_url: None,
                swatch_filament_id: None,
                usage_source: Some("foreman_progress".into()),
            },
        )
        .await
        .expect("old job");
        r.sched.expect_start(1, vec![], false).await;
        r.sched.job_sent(1, 10, "file10.gcode").await;
        let jobs = r.jobs().await;
        assert_eq!(jobs.len(), 2);
        let o = jobs.iter().find(|j| j.id == old.id).expect("old");
        assert_eq!(o.end, JobEnd::Error);
        assert_eq!(o.file_id, None, "the new file was not attached to it");
    }

    #[tokio::test]
    async fn print_started_on_the_printer_is_recorded_without_deduction() {
        let r = rig(None).await;
        r.env.set_state(2, PrinterState::Offline);
        let mut s = st(PrinterState::Printing, None);
        s.filename = Some("from_mainsail.gcode".into());
        r.push(1, s).await;
        let j = &r.jobs().await[0];
        assert_eq!(
            (j.file_id, j.file_name.as_str()),
            (None, "from_mainsail.gcode")
        );
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;
        assert_eq!(r.jobs().await[0].end, JobEnd::Complete);
        assert!(
            r.deductions().is_empty(),
            "no plan, no spool: nothing to deduct"
        );
        assert!(!r.plate(1).await);
    }

    /// W9 (5.1): a queued project print that finishes on a (mock) printer marks
    /// its own plate through the job engine; the job is linked to the plate.
    #[tokio::test]
    async fn finished_project_print_marks_its_plate() {
        use foreman_core::{projects::ToolSlot, repo::project::NewProject};
        let r = rig(None).await;
        r.file(10, spool_file());
        r.file(11, spool_file());
        r.env.set_state(2, PrinterState::Offline);
        let tools = vec![ToolSlot {
            tool: 0,
            slot: "PRIMARY".into(),
        }];
        let pid = repo::project::create_project(
            &r.pool,
            &NewProject {
                name: "Clips",
                template_id: None,
                template_name: None,
                sets: 1,
                due_date: None,
                slots: vec![("PRIMARY".into(), None, None, Some(7))],
                plates: vec![
                    repo::project::NewPlate {
                        name: "A".into(),
                        file_id: 10,
                        plate: None,
                        copies: 1,
                        tools: tools.clone(),
                    },
                    repo::project::NewPlate {
                        name: "B".into(),
                        file_id: 11,
                        plate: None,
                        copies: 2,
                        tools,
                    },
                ],
            },
        )
        .await
        .expect("project");
        let plates = repo::project::plates(&r.pool, pid).await.expect("plates");
        let item = r.add(11, Some(1)).await;
        repo::project::link_queue_item(&r.pool, item, plates[1].id)
            .await
            .expect("link");

        assert_eq!(r.tick().await, 1);
        r.push(1, st(PrinterState::Printing, None)).await;
        r.push(1, st(PrinterState::Idle, Some(PrintEnd::Complete)))
            .await;

        let after = repo::project::plates(&r.pool, pid).await.expect("plates");
        assert_eq!(
            (after[0].printed, after[1].printed),
            (0, 1),
            "plate B, not A"
        );
        let job_plate: Option<i64> =
            sqlx::query_scalar("SELECT project_plate_id FROM job WHERE queue_item_id = ?")
                .bind(item)
                .fetch_one(&r.pool)
                .await
                .expect("job");
        assert_eq!(job_plate, Some(plates[1].id));
        assert_eq!(
            repo::project::get_project(&r.pool, pid)
                .await
                .expect("p")
                .status,
            "active",
            "B wants 2 copies, A none printed yet"
        );
    }
}

/// The live deduction path: spoolman-rs `use_weight` on a real SQLite Spoolman DB.
#[tokio::test]
async fn live_spoolman_deduction_updates_the_spool_and_broadcasts() {
    use spoolman_rs::{
        config::{DbType, SpoolmanConfig},
        db::{filament, spool, Db},
        models::{CreateFilamentRequest, CreateSpoolRequest},
        state::AppState,
    };
    let dir = tempfile::TempDir::new().expect("tmp");
    let cfg = SpoolmanConfig {
        db_type: DbType::Sqlite,
        db_host: None,
        db_port: None,
        db_name: None,
        db_username: None,
        db_password: None,
        data_dir: dir.path().to_path_buf(),
        logs_dir: dir.path().to_path_buf(),
        backups_dir: dir.path().join("backups"),
        host: "127.0.0.1".into(),
        port: 0,
        base_path: String::new(),
        automatic_backup: false,
    };
    let db = Db::connect(&cfg).await.expect("spoolman db");
    let f: CreateFilamentRequest = serde_json::from_value(
        serde_json::json!({"density": 1.24, "diameter": 1.75, "material": "PLA"}),
    )
    .expect("filament req");
    let f = filament::create(&db.pool, &db.engine, &f)
        .await
        .expect("filament");
    let s: CreateSpoolRequest =
        serde_json::from_value(serde_json::json!({"filament_id": f.id, "initial_weight": 1000.0}))
            .expect("spool req");
    let s = spool::create(&db.pool, &db.engine, &s)
        .await
        .expect("spool");
    let sm = AppState::new(db, cfg);
    let mut events = sm.event_tx.subscribe();

    crate::scheduler::spoolman_deduct(&sm, s.id, 12.5)
        .await
        .expect("deduct");
    let after = spool::find_by_id(&sm.db.pool, s.id).await.expect("spool");
    assert_eq!(after.used_weight, 12.5);
    assert!(
        events.try_recv().is_ok(),
        "spool update broadcast to Spoolman clients"
    );
    assert!(crate::scheduler::spoolman_deduct(&sm, 9999, 1.0)
        .await
        .is_err());
}

// ---------------------------------------------------------------------------
// Spool ranges, reweigh and the Spoolman API hook (filament engine)
// ---------------------------------------------------------------------------

mod ranges {
    use super::*;
    use axum::{
        body::Body,
        http::{header, Request},
    };
    use foreman_core::{
        repo::usage_ledger::{self as ledger, LedgerKind},
        usage::Range,
    };
    use serde_json::{json, Value};
    use spoolman_rs::{
        config::{DbType, SpoolmanConfig},
        db::{extra_field, filament, spool, Db},
        models::{CreateFilamentRequest, CreateSpoolRequest},
        state::AppState,
    };
    use tower::ServiceExt;

    use crate::usage_engine;

    /// A real Spoolman database with one 1000 g spool (and Foreman's default extra fields).
    async fn real_spoolman() -> (tempfile::TempDir, AppState, i64) {
        let dir = tempfile::TempDir::new().expect("tmp");
        let cfg = SpoolmanConfig {
            db_type: DbType::Sqlite,
            db_host: None,
            db_port: None,
            db_name: None,
            db_username: None,
            db_password: None,
            data_dir: dir.path().to_path_buf(),
            logs_dir: dir.path().to_path_buf(),
            backups_dir: dir.path().join("backups"),
            host: "127.0.0.1".into(),
            port: 0,
            base_path: String::new(),
            automatic_backup: false,
        };
        let db = Db::connect(&cfg).await.expect("spoolman db");
        extra_field::ensure_foreman_defaults(&db.pool, &db.engine)
            .await
            .expect("defaults");
        let f: CreateFilamentRequest =
            serde_json::from_value(json!({"density": 1.24, "diameter": 1.75, "material": "PLA"}))
                .expect("filament req");
        let f = filament::create(&db.pool, &db.engine, &f)
            .await
            .expect("filament");
        let s: CreateSpoolRequest =
            serde_json::from_value(json!({"filament_id": f.id, "initial_weight": 1000.0}))
                .expect("spool req");
        let s = spool::create(&db.pool, &db.engine, &s)
            .await
            .expect("spool");
        (dir, AppState::new(db, cfg), s.id)
    }

    async fn api(sm: &AppState, method: &str, uri: &str, body: Value) -> Value {
        let app = spoolman_rs::api::router("").with_state(sm.clone());
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request");
        let res = app.oneshot(req).await.expect("response");
        assert!(
            res.status().is_success(),
            "{method} {uri}: {}",
            res.status()
        );
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }

    async fn wait_for_rows(
        pool: &sqlx::SqlitePool,
        spool: i64,
        n: usize,
    ) -> Vec<ledger::LedgerRow> {
        for _ in 0..100 {
            let rows = ledger::for_spool(pool, spool, 50).await.expect("rows");
            if rows.len() >= n {
                return rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        ledger::for_spool(pool, spool, 50).await.expect("rows")
    }

    /// Two finished 100 g prints leave 800 g ± the slicer error, written to the spool the
    /// Spoolman way (extra fields, JSON-encoded strings) while remaining_weight stays the
    /// best estimate; a reweigh puts the spool at the entered weight and clears the range.
    #[tokio::test]
    async fn the_range_lives_in_extra_fields_and_a_reweigh_resets_it() {
        let r = rig(None).await;
        let (_d, sm, id) = real_spoolman().await;
        let st = foreman_core::usage::UsageSettings::default();
        for job in [1, 2] {
            let fin =
                foreman_core::usage::used_range(100.0, foreman_core::usage::Basis::Finished, &st);
            let row = ledger::insert_once(
                &r.pool,
                &ledger::key(job, 0, LedgerKind::Reconcile),
                Some(job),
                0,
                id,
                LedgerKind::Reconcile,
                fin,
                None,
            )
            .await
            .expect("row")
            .expect("new");
            crate::scheduler::spoolman_deduct(&sm, id, 100.0)
                .await
                .expect("deduct");
            ledger::mark_applied(&r.pool, row.id, 100.0)
                .await
                .expect("applied");
        }
        let range = usage_engine::refresh_range(&r.pool, &sm, id)
            .await
            .expect("range");
        assert_eq!((range.best, range.min, range.max), (800.0, 790.0, 810.0));
        let s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        assert_eq!(
            s.remaining_weight,
            Some(800.0),
            "remaining_weight is the best estimate"
        );
        assert_eq!(s.extra.get("remaining_min"), Some(&json!("790")));
        assert_eq!(s.extra.get("remaining_max"), Some(&json!("810")));
        let seen = usage_engine::range_from_extra(s.remaining_weight, &s.extra).expect("range");
        assert_eq!((seen.best, seen.min, seen.max), (800.0, 790.0, 810.0));

        // The owner weighs it: 784 g.
        let after = usage_engine::reweigh(&r.pool, &sm, id, 784.0)
            .await
            .expect("reweigh");
        assert_eq!((after.best, after.min, after.max), (784.0, 784.0, 784.0));
        let s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        assert_eq!(s.remaining_weight, Some(784.0));
        assert!(!s.extra.contains_key("remaining_min"), "{:?}", s.extra);
        let rows = ledger::for_spool(&r.pool, id, 10).await.expect("rows");
        assert_eq!(rows[0].kind, LedgerKind::Reweigh);
        assert_eq!(
            rows[0].range,
            Range::exact(16.0),
            "16 g more used than assumed"
        );
        // A bad number is refused and changes nothing.
        assert!(usage_engine::reweigh(&r.pool, &sm, id, -1.0).await.is_err());
    }

    /// Foreman's own deductions can make a range too wide too: settling a job asks for a
    /// reweigh, live steps don't (a dismissed item would come back every percent).
    #[tokio::test]
    async fn a_range_widened_by_foremans_own_deduction_asks_for_a_reweigh() {
        let r = rig(None).await;
        let (_d, sm, id) = real_spoolman().await;
        let (tx, _rx) = broadcast::channel(8);
        ledger::add_applied(
            &r.pool,
            None,
            0,
            id,
            LedgerKind::Stop,
            Range {
                best: 100.0,
                min: 60.0,
                max: 140.0,
            },
            None,
        )
        .await
        .expect("row");
        usage_engine::refresh_and_check(&r.pool, &sm, &tx, id)
            .await
            .expect("check");
        let kind = format!("{}:{id}", usage_engine::KIND_WIDE);
        let open = |k: String| {
            let pool = r.pool.clone();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM attention_item WHERE kind = ? AND cleared_at IS NULL",
                )
                .bind(k)
                .fetch_one(&pool)
                .await
                .expect("q")
            }
        };
        assert_eq!(open(kind.clone()).await, 1, "80 g wide > 50 g");
        usage_engine::reweigh(&r.pool, &sm, id, 900.0)
            .await
            .expect("reweigh");
        usage_engine::refresh_and_check(&r.pool, &sm, &tx, id)
            .await
            .expect("check");
        assert_eq!(open(kind).await, 0);
    }

    #[tokio::test]
    async fn settling_a_job_checks_the_range_and_live_steps_do_not() {
        let r = rig(None).await;
        r.file(
            10,
            FileMeta {
                tools: vec![ToolUsage {
                    grams: Some(50.0),
                    spool_id: Some(7),
                    ..Default::default()
                }],
                ..file("PLA", "#FFFFFF")
            },
        );
        r.env.set_state(2, PrinterState::Offline);
        r.add(10, Some(1)).await;
        assert_eq!(r.tick().await, 1);
        let at = |state, progress, print_end| PrinterStatus {
            progress: Some(progress),
            print_end,
            ..status(state, vec![])
        };
        for p in [0.2, 0.5] {
            r.sched
                .on_status(1, &at(PrinterState::Printing, p, None))
                .await;
        }
        assert!(r.env.lock().settled.is_empty());
        let end = Some(foreman_core::events::PrintEnd::Complete);
        r.sched
            .on_status(1, &at(PrinterState::Idle, 1.0, end))
            .await;
        assert_eq!(r.env.lock().settled, vec![7]);
    }

    /// The real Spoolman API on 7912: a host's `PUT /use` becomes a measured row and a
    /// direct `remaining_weight` PATCH becomes a reweigh row that resets the range.
    #[tokio::test]
    async fn use_calls_and_direct_weight_edits_on_the_api_reach_the_ledger() {
        let r = rig(None).await;
        let (_d, sm, id) = real_spoolman().await;
        let (tx, _rx) = broadcast::channel(8);
        usage_engine::start(
            r.pool.clone(),
            r.env.clone(),
            Some(sm.clone()),
            Arc::new(tx),
        );

        // Moonraker reports 80 g.
        api(
            &sm,
            "PUT",
            &format!("/api/v1/spool/{id}/use"),
            json!({"use_weight": 80.0}),
        )
        .await;
        let rows = wait_for_rows(&r.pool, id, 1).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, LedgerKind::Measured);
        assert_eq!(rows[0].range.best, 80.0);
        assert!(
            (rows[0].range.max - 80.8).abs() < 1e-9,
            "{:?}",
            rows[0].range
        );
        // The range reached the spool's extra fields.
        let mut s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        for _ in 0..100 {
            if s.extra.contains_key("remaining_min") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        }
        assert_eq!(
            s.extra.get("remaining_min"),
            Some(&json!("919.2")),
            "{:?}",
            s.extra
        );

        // Someone types the weight in directly: a reweigh.
        api(
            &sm,
            "PATCH",
            &format!("/api/v1/spool/{id}"),
            json!({"remaining_weight": 900.0}),
        )
        .await;
        let rows = wait_for_rows(&r.pool, id, 2).await;
        assert_eq!(rows[0].kind, LedgerKind::Reweigh, "{rows:?}");
        let mut s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        for _ in 0..100 {
            if !s.extra.contains_key("remaining_min") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            s = spool::find_by_id(&sm.db.pool, id).await.expect("spool");
        }
        assert_eq!(s.remaining_weight, Some(900.0));
        assert!(
            !s.extra.contains_key("remaining_min"),
            "range reset: {:?}",
            s.extra
        );
        // Editing something else on the spool is not a reweigh.
        api(
            &sm,
            "PATCH",
            &format!("/api/v1/spool/{id}"),
            json!({"comment": "x"}),
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(
            ledger::for_spool(&r.pool, id, 10)
                .await
                .expect("rows")
                .len(),
            2
        );
    }

    /// Spoolman can't be reached when a closing row is written: the row waits in the
    /// ledger and the next start pushes it, once.
    #[tokio::test]
    async fn rows_spoolman_never_received_are_pushed_once_at_start() {
        let r = rig(None).await;
        let row = ledger::insert_once(
            &r.pool,
            "job:9:tool:0:reconcile",
            Some(9),
            0,
            7,
            LedgerKind::Reconcile,
            Range::exact(12.5),
            None,
        )
        .await
        .expect("row")
        .expect("new");
        assert_eq!(row.applied_best, 0.0);
        assert_eq!(
            usage_engine::apply_pending(&r.pool, r.env.as_ref())
                .await
                .expect("apply"),
            1
        );
        assert_eq!(
            usage_engine::apply_pending(&r.pool, r.env.as_ref())
                .await
                .expect("apply"),
            0
        );
        assert_eq!(
            r.env.lock().deductions.clone(),
            vec![(7, 12.5)],
            "pushed once"
        );
    }
}
