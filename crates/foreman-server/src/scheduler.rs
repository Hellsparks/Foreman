//! Queue scheduler (task 3.5).
//!
//! One loop decides what prints next. It wakes on events (a printer went idle or came
//! online, a plate was cleared, an item was added or moved) and every 30 s.
//!
//! - A printer's own queue goes first: a free printer takes its head item when the
//!   compatibility engine says Ready.
//! - A free printer with an empty queue can take fleet items. Each fleet item, in
//!   order, goes to the Ready printer with the best loaded-filament match
//!   ([`compat::filament_score`]), then by printer sort order.
//! - Free = `auto_start_from_queue` on, no sending/printing item, and Ready (online,
//!   idle, plate clear, compatible). Ready includes the plate gate: a finished print
//!   sets `plate_clear` false and raises a `print_finished` Attention item; its
//!   "Plate cleared" action sets it true again and wakes the loop.
//! - Ticks run under one lock and claim items in the DB (waiting → sending) before
//!   dispatching, so one printer never gets two jobs.
//!
//! Every decision is logged at debug (`skipped <printer>: <verdict>`).

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use foreman_core::{
    compat::{self, PrinterSnapshot, Verdict},
    domain::{FileMeta, Job, JobEnd, QueueItem, QueueStatus},
    error::AppError,
    events::{
        AttentionItemEvent, ConnectionEventKind, PrintEnd, PrinterState, PrinterStatus, ServerEvent,
    },
    library::LibraryStore,
    repo,
};
use sqlx::SqlitePool;
use tokio::{
    sync::{broadcast, Mutex, Notify},
    task::JoinHandle,
};
use tracing::{debug, info, warn};

use crate::{
    driver_manager::DriverManager,
    job_engine::{self, ENDED_UNSEEN},
};

/// Attention kind raised when a print ends; its action is "Plate cleared".
pub const PLATE_ATTENTION: &str = "print_finished";

/// A printing item whose printer stays idle this long without ever being seen
/// printing is marked failed.
const NEVER_STARTED_AFTER: Duration = Duration::from_secs(120);

/// The end of a print nobody saw end: the job is closed unrated, its outcome unknown,
/// and its filament runs from the last confirmed progress to all of it (doc 11).
fn unknown_end() -> PrinterStatus {
    PrinterStatus {
        state: PrinterState::Idle,
        print_end: Some(PrintEnd::Error),
        print_end_guessed: true,
        print_message: Some(ENDED_UNSEEN.into()),
        ..Default::default()
    }
}

fn job_age(job: &Job) -> Duration {
    chrono::DateTime::parse_from_rfc3339(&job.started_at)
        .ok()
        .and_then(|t| Utc::now().signed_duration_since(t).to_std().ok())
        .unwrap_or_default()
}

/// A print's name without path, extension, case and punctuation. None when it can't
/// identify the print: an 8.3 short name, Bambu's `plate_1.gcode`, no name.
fn print_key(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if base.contains('~') || base == "(unknown file)" {
        return None;
    }
    let mut base = base.to_lowercase();
    while let Some(s) = [".gcode", ".gco", ".bgcode", ".3mf", ".g"]
        .iter()
        .find_map(|e| base.strip_suffix(e))
    {
        base = s.to_owned();
    }
    let key: String = base.chars().filter(|c| c.is_alphanumeric()).collect();
    let only_plate = key
        .strip_prefix("plate")
        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
    (!key.is_empty() && !only_plate).then_some(key)
}

/// The two names are certainly different prints (a long name may be cut short).
fn other_print_name(job: &str, printer: Option<&str>) -> bool {
    match (print_key(job), printer.and_then(print_key)) {
        (Some(a), Some(b)) => {
            let (short, long) = if a.len() < b.len() {
                (&a, &b)
            } else {
                (&b, &a)
            };
            a != b && !(short.chars().count() >= 20 && long.starts_with(short.as_str()))
        }
        _ => false,
    }
}

/// What the printer prints now can't be `job`: another file, the progress went back, or
/// it began long after the job did.
fn another_print(job: &Job, status: &PrinterStatus) -> bool {
    let went_back = match (status.progress, job.progress_confirmed) {
        (Some(p), Some(seen)) => p > 0.0 && p + 0.05 < seen,
        _ => false,
    };
    // Print time excludes pauses, so only a gap no pause explains counts.
    let began_later = status
        .print_duration
        .is_some_and(|d| job_age(job).as_secs_f64() > d + 24.0 * 3600.0);
    other_print_name(&job.file_name, status.filename.as_deref()) || went_back || began_later
}

// ---------------------------------------------------------------------------
// Environment (live printers, or mocks in tests)
// ---------------------------------------------------------------------------

/// What the scheduler needs from the outside world.
/// A Library file copied to a printer.
#[derive(Debug, Clone)]
pub struct Uploaded {
    /// What to start: the path the printer stored it under (PrusaLink: 8.3).
    pub path: String,
    /// What to show and record on the job: the Library file's name.
    pub name: String,
}

#[async_trait]
pub trait SchedEnv: Send + Sync + 'static {
    /// Every printer with its capabilities and last status (sorted by sort order).
    async fn snapshots(&self) -> Vec<PrinterSnapshot>;
    /// Parsed facts of a Library file.
    async fn file_meta(&self, file_id: i64) -> Result<FileMeta, AppError>;
    /// Copy the Library file to the printer; returns the path to start and the name
    /// to show.
    async fn upload(&self, printer_id: i64, file_id: i64) -> Result<Uploaded, AppError>;
    /// Start printing a file already on the printer (`file_id`: the Library file it
    /// came from, for what a Bambu needs: its plate's filaments matched to slots;
    /// `plate`: which plate of a multi-plate file, None = plate 1).
    async fn start(
        &self,
        printer_id: i64,
        file_id: i64,
        plate: Option<u32>,
        name: &str,
    ) -> Result<(), AppError>;
    /// Take `grams` off a Spoolman spool (Foreman-reported usage, 3.6).
    async fn deduct(&self, spool_id: i64, grams: f64) -> Result<(), AppError>;
    /// Grams per mm of a spool's filament, from its own density and diameter. `None`
    /// when the spool is unknown (the material's usual density then stands in).
    async fn spool_grams_per_mm(&self, _spool_id: i64) -> Option<f64> {
        None
    }
    /// Recompute a spool's range (lowest / highest it could hold) from the usage ledger
    /// and store it on the spool.
    async fn refresh_spool_range(&self, _spool_id: i64) -> Result<(), AppError> {
        Ok(())
    }
    /// The same once a job's use is settled, plus the "reweigh it" Attention item when
    /// the range got too wide. Not on live steps: a dismissed item would come back with
    /// every percent.
    async fn settle_spool_range(&self, spool_id: i64) -> Result<(), AppError> {
        self.refresh_spool_range(spool_id).await
    }
    /// This Foreman's Spoolman API address, to tell a host that reports here from one
    /// that reports to another Spoolman.
    async fn own_spoolman(&self) -> foreman_core::host_spool::OwnSpoolman {
        foreman_core::host_spool::OwnSpoolman::default()
    }
    /// Record on a Spoolman filament that its swatch has been printed.
    async fn mark_swatch_printed(&self, filament_id: i64) -> Result<(), AppError>;
    /// Filaments whose swatches are labelled objects in a Library print file.
    async fn swatches_in_file(&self, _file_id: i64) -> Vec<i64> {
        Vec::new()
    }
    /// Clear Moonraker's active spool (its `[spoolman]` link) on a printer, so it
    /// stops counting extrusion against one spool. A Moonraker server call, not a
    /// printer command.
    async fn release_active_spool(&self, _printer_id: i64) -> Result<(), AppError> {
        Ok(())
    }
    /// Give Moonraker its active spool back after a print it was released for.
    async fn restore_active_spool(&self, _printer_id: i64, _spool_id: i64) -> Result<(), AppError> {
        Ok(())
    }
    /// Thumbnail URL of a Library file, if it has one.
    async fn thumb_url(&self, _file_id: i64) -> Option<String> {
        None
    }
    /// Filament tracking mode (jobs carry no spools while it is Off).
    fn filament_mode(&self) -> foreman_core::tracking::FilamentMode {
        foreman_core::tracking::FilamentMode::Full
    }
    /// The printer host's spool plugin, classified (OctoPrint-Spoolman pointed at
    /// this Foreman reports usage itself).
    async fn host_spool(
        &self,
        _printer_id: i64,
    ) -> Option<foreman_core::host_spool::HostSpoolState> {
        None
    }
    /// Bambu: remember the file filament → AMS slot mapping a start command was sent
    /// with, so the job that opens for it records the slots actually used.
    fn record_sent_slots(&self, _printer_id: i64, _slots: Vec<(u32, u32)>) {}
    /// The mapping recorded for the print now starting on `printer_id` (empty: none).
    fn sent_slots(&self, _printer_id: i64) -> Vec<(u32, u32)> {
        Vec::new()
    }
    /// Forget it when the print ends, so a print started on the printer never inherits it.
    fn forget_sent_slots(&self, _printer_id: i64) {}
    /// The print now starting on `printer_id` was sent "without a spool": its job names
    /// no spool and nothing is deducted. Forgotten with the sent slots.
    fn record_untracked(&self, _printer_id: i64, _untracked: bool) {}
    fn untracked(&self, _printer_id: i64) -> bool {
        false
    }
}

/// The real environment: drivers + Library.
pub struct LiveEnv {
    pub pool: SqlitePool,
    pub drivers: Arc<DriverManager>,
    pub library: Arc<LibraryStore>,
    /// The built-in Spoolman and the filament tracking mode.
    pub tracking: Arc<crate::tracking::Tracking>,
    /// Slots each printer's current start was sent with (see `record_sent_slots`).
    pub sent_slots: std::sync::Mutex<HashMap<i64, Vec<(u32, u32)>>>,
    /// Printers whose current start was sent without a spool (see `record_untracked`).
    pub untracked: std::sync::Mutex<std::collections::HashSet<i64>>,
}

#[async_trait]
impl SchedEnv for LiveEnv {
    async fn mark_swatch_printed(&self, filament_id: i64) -> Result<(), AppError> {
        // Filament records exist in every tracking mode (store, not spools).
        let sm = self
            .tracking
            .store()
            .ok_or_else(|| AppError::Internal("Spoolman is not running".into()))?;
        crate::filaments::set_swatch(sm, filament_id, true, Some(chrono::Utc::now()))
            .await
            .map(|_| ())
    }

    async fn swatches_in_file(&self, file_id: i64) -> Vec<i64> {
        let read = async {
            let path = self.library.file_path(file_id).await?;
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let format = foreman_core::library::format_of(name);
            tokio::task::spawn_blocking(move || {
                foreman_core::library::swatches::swatches_in(&path, format)
            })
            .await
            .map_err(|e| AppError::Internal(format!("swatch scan: {e}")))?
        };
        read.await.unwrap_or_else(|e| {
            warn!(file_id, "could not look for swatches in the file: {e}");
            Vec::new()
        })
    }

    async fn snapshots(&self) -> Vec<PrinterSnapshot> {
        let printers = repo::printer::list(&self.pool).await.unwrap_or_default();
        let mut snaps = Vec::with_capacity(printers.len());
        for p in printers {
            snaps.push(crate::spools::snapshot(&self.drivers, &self.tracking, p).await);
        }
        snaps
    }

    async fn file_meta(&self, file_id: i64) -> Result<FileMeta, AppError> {
        self.library.details(file_id).await?.meta.ok_or_else(|| {
            AppError::InvalidInput("file has no parsed metadata (not a printable file?)".into())
        })
    }

    async fn upload(&self, printer_id: i64, file_id: i64) -> Result<Uploaded, AppError> {
        let entry = self.library.get(file_id).await?;
        let abs = self.library.file_path(file_id).await?;
        let (_name, storage) = self
            .drivers
            .storage(printer_id)
            .await
            .ok_or_else(|| AppError::Driver("printer has no accessible storage".into()))?;
        let progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let dest = crate::exports::printer_file_name(self.tracking.store(), &entry.name).await;
        let path = storage
            .upload_to_print(&dest, &abs, progress)
            .await
            .map_err(|e| AppError::Driver(format!("upload failed: {e}")))?;
        Ok(Uploaded {
            path,
            name: entry.name,
        })
    }

    async fn start(
        &self,
        printer_id: i64,
        file_id: i64,
        plate: Option<u32>,
        name: &str,
    ) -> Result<(), AppError> {
        let driver = self
            .drivers
            .get_driver(printer_id)
            .await
            .ok_or_else(|| AppError::Driver("no driver for printer".into()))?;
        // Queued prints start their plate (default 1) with the default options.
        let mut opts = foreman_core::driver::StartOptions {
            plate,
            ..Default::default()
        };
        let printer = repo::printer::get(&self.pool, printer_id).await?;
        if printer.firmware == foreman_core::domain::FirmwareKind::Bambu {
            let meta = self.file_meta(file_id).await?;
            let status = self.drivers.get_status(printer_id).await;
            opts = crate::bambu_send::resolve(&printer, &meta, status.as_ref(), opts)?;
            let abs = self.library.file_path(file_id).await?;
            opts = crate::bambu_send::with_md5(&printer, &abs, opts).await?;
            self.record_sent_slots(printer_id, opts.slots.clone());
        }
        driver
            .start_print_with(name, &opts)
            .await
            .map_err(|e| AppError::Driver(format!("start_print failed: {e}")))
    }

    async fn deduct(&self, spool_id: i64, grams: f64) -> Result<(), AppError> {
        let sm = self
            .tracking
            .spools()
            .ok_or_else(|| AppError::Internal("filament tracking is off".into()))?;
        spoolman_deduct(sm, spool_id, grams).await
    }

    async fn spool_grams_per_mm(&self, spool_id: i64) -> Option<f64> {
        let sm = self.tracking.spools()?;
        match crate::spools::spool(sm, spool_id).await {
            Ok(s) => Some(s.grams_per_mm()),
            Err(e) => {
                warn!(spool_id, "filament density: {e}");
                None
            }
        }
    }

    async fn release_active_spool(&self, printer_id: i64) -> Result<(), AppError> {
        crate::spools::set_slot(&self.drivers, self.tracking.spools(), printer_id, 0, None).await
    }

    async fn restore_active_spool(&self, printer_id: i64, spool_id: i64) -> Result<(), AppError> {
        crate::spools::set_slot(
            &self.drivers,
            self.tracking.spools(),
            printer_id,
            0,
            Some(spool_id),
        )
        .await
    }

    async fn refresh_spool_range(&self, spool_id: i64) -> Result<(), AppError> {
        let Some(sm) = self.tracking.spools() else {
            return Ok(());
        };
        crate::usage_engine::refresh_range(&self.pool, sm, spool_id)
            .await
            .map(|_| ())
    }

    async fn settle_spool_range(&self, spool_id: i64) -> Result<(), AppError> {
        let Some(sm) = self.tracking.spools() else {
            return Ok(());
        };
        crate::usage_engine::refresh_and_check(&self.pool, sm, self.drivers.bus(), spool_id).await
    }

    async fn own_spoolman(&self) -> foreman_core::host_spool::OwnSpoolman {
        crate::host_link::own_spoolman(&self.tracking)
            .await
            .unwrap_or_default()
    }

    fn filament_mode(&self) -> foreman_core::tracking::FilamentMode {
        self.tracking.mode()
    }

    fn record_sent_slots(&self, printer_id: i64, slots: Vec<(u32, u32)>) {
        self.sent_slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(printer_id, slots);
    }

    fn sent_slots(&self, printer_id: i64) -> Vec<(u32, u32)> {
        self.sent_slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&printer_id)
            .cloned()
            .unwrap_or_default()
    }

    fn forget_sent_slots(&self, printer_id: i64) {
        self.sent_slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&printer_id);
        self.record_untracked(printer_id, false);
    }

    fn record_untracked(&self, printer_id: i64, untracked: bool) {
        let mut set = self.untracked.lock().unwrap_or_else(|p| p.into_inner());
        if untracked {
            set.insert(printer_id);
        } else {
            set.remove(&printer_id);
        }
    }

    fn untracked(&self, printer_id: i64) -> bool {
        self.untracked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&printer_id)
    }

    async fn host_spool(
        &self,
        printer_id: i64,
    ) -> Option<foreman_core::host_spool::HostSpoolState> {
        crate::host_link::state(&self.drivers, &self.tracking, printer_id).await
    }

    async fn thumb_url(&self, file_id: i64) -> Option<String> {
        self.library
            .get(file_id)
            .await
            .ok()
            .and_then(|e| e.thumb_url)
    }
}

/// Take `grams` off a spool in the built-in Spoolman and tell its websocket
/// clients (Spoolman UI, Moonraker) the spool changed.
pub async fn spoolman_deduct(
    sm: &spoolman_rs::state::AppState,
    spool_id: i64,
    grams: f64,
) -> Result<(), AppError> {
    let spool = spoolman_rs::db::spool::use_weight(&sm.db.pool, spool_id, grams)
        .await
        .map_err(|e| AppError::Internal(format!("spoolman use_weight: {e}")))?;
    spoolman_rs::ws::broadcast(&sm.event_tx, "updated", "spool", spool.id, &spool);
    Ok(())
}

// ---------------------------------------------------------------------------
// Scheduler
// ---------------------------------------------------------------------------

/// Result of "start next now" on one printer.
#[derive(Debug, Clone)]
pub struct StartNext {
    pub item_id: i64,
    pub file: String,
    pub dry_run: bool,
    pub message: String,
}

pub struct Scheduler {
    pool: SqlitePool,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    env: Arc<dyn SchedEnv>,
    kick: Notify,
    /// Serialises ticks and manual starts.
    tick_lock: Mutex<()>,
    /// Last printer state seen on the bus (for finished/started transitions).
    last_state: Mutex<HashMap<i64, PrinterState>>,
    /// Printers seen printing since their current queue item was dispatched.
    seen_running: Mutex<HashMap<i64, bool>>,
    /// Last progress percent recorded on each printer's running job.
    progress_steps: Mutex<HashMap<i64, (i64, Vec<f64>)>>,
    /// Printers found printing after a gap, whose open job may be an older print's.
    unverified: Mutex<HashSet<i64>>,
}

impl Scheduler {
    pub fn new(
        pool: SqlitePool,
        bus_tx: Arc<broadcast::Sender<ServerEvent>>,
        env: Arc<dyn SchedEnv>,
    ) -> Arc<Self> {
        Arc::new(Self {
            pool,
            bus_tx,
            env,
            kick: Notify::new(),
            tick_lock: Mutex::new(()),
            last_state: Mutex::new(HashMap::new()),
            seen_running: Mutex::new(HashMap::new()),
            progress_steps: Mutex::new(HashMap::new()),
            unverified: Mutex::new(HashSet::new()),
        })
    }

    /// Reset interrupted uploads, then run the loop and the event listener.
    pub fn spawn(self: &Arc<Self>) {
        // Before the first pass, so no status falls between the two.
        let mut rx = self.bus_tx.subscribe();
        let me = Arc::clone(self);
        tokio::spawn(async move {
            match repo::queue::reset_sending(&me.pool).await {
                Ok(0) => {}
                Ok(n) => info!(n, "queue: interrupted uploads back to waiting"),
                Err(e) => warn!("queue: reset sending items: {e}"),
            }
            loop {
                let _ = me.tick().await;
                tokio::select! {
                    _ = me.kick.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                }
            }
        });

        let me = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ServerEvent::PrinterStatus { printer_id, status }) => {
                        if me.on_status(printer_id, &status).await {
                            me.kick();
                        }
                    }
                    Ok(ServerEvent::PrinterConnection { event, .. })
                        if event.kind == ConnectionEventKind::Online =>
                    {
                        me.kick()
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("scheduler: event listener lagged by {n}");
                        // A start or an end may be among the lost events.
                        for snap in me.env.snapshots().await {
                            if let Some(st) = snap.status {
                                if me.on_status(snap.printer.id, &st).await {
                                    me.kick();
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    /// Wake the loop (item added/moved, plate cleared, printer idle).
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    fn changed(&self, printer_id: Option<i64>) {
        let _ = self.bus_tx.send(ServerEvent::QueueChanged { printer_id });
    }

    /// Tell clients a queue changed and wake the loop.
    pub fn queue_changed(&self, printer_id: Option<i64>) {
        self.changed(printer_id);
        self.kick();
    }

    /// One scheduling pass. Returns the dispatch tasks it started (tests await them).
    pub async fn tick(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        let _guard = self.tick_lock.lock().await;
        let mut started = Vec::new();

        let board = match repo::queue::list_board(&self.pool).await {
            Ok(b) => b,
            Err(e) => {
                warn!("scheduler: list queue: {e}");
                return started;
            }
        };
        let snaps = self.env.snapshots().await;
        self.catch_up(&snaps).await;
        self.fail_never_started(&board, &snaps).await;

        let waiting = |lane: Option<i64>| -> Vec<&QueueItem> {
            board
                .iter()
                .filter(|i| i.status == QueueStatus::Waiting && i.printer_id == lane)
                .collect()
        };
        let fleet = waiting(None);
        if board.iter().all(|i| i.status != QueueStatus::Waiting) {
            return started;
        }

        let mut meta_cache: HashMap<i64, Option<FileMeta>> = HashMap::new();
        let mut free: Vec<&PrinterSnapshot> = Vec::new();

        // 1. Printer queues: each free printer takes its own head item.
        for snap in &snaps {
            let p = &snap.printer;
            if !p.auto_start_from_queue {
                debug!(printer = %p.name, "skipped {}: auto_start_from_queue is off", p.name);
                continue;
            }
            if let Some(a) = board
                .iter()
                .find(|i| i.status.is_active() && i.printer_id == Some(p.id))
            {
                debug!(
                    printer = %p.name,
                    "skipped {}: already has a job ({} is {})",
                    p.name,
                    a.file_name,
                    a.status.as_str()
                );
                continue;
            }
            let own = waiting(Some(p.id));
            let Some(head) = own.first() else {
                free.push(snap);
                continue;
            };
            let Some(meta) = self.meta(&mut meta_cache, head).await else {
                continue;
            };
            let v = compat::check(&meta, snap);
            if v.verdict == Verdict::Ready {
                debug!(item = head.id, printer = %p.name, "dispatch {} → {} (printer queue head)", head.file_name, p.name);
                if let Some(h) = self.claim_and_spawn(head, p.id).await {
                    started.push(h);
                }
            } else {
                debug!(
                    item = head.id,
                    "skipped {}: {:?} ({}) — waits for its own queue head {}",
                    p.name,
                    v.verdict,
                    v.reason,
                    head.file_name
                );
            }
        }

        // 2. Fleet queue: next item → best Ready free printer.
        for item in fleet {
            if free.is_empty() {
                debug!(item = item.id, "fleet {}: no free printer", item.file_name);
                break;
            }
            let Some(meta) = self.meta(&mut meta_cache, item).await else {
                continue;
            };
            let mut best: Option<(usize, u32)> = None;
            for (idx, snap) in free.iter().enumerate() {
                let v = compat::check(&meta, snap);
                if v.verdict != Verdict::Ready {
                    debug!(
                        item = item.id,
                        "skipped {}: {:?} ({}) for fleet item {}",
                        snap.printer.name,
                        v.verdict,
                        v.reason,
                        item.file_name
                    );
                    continue;
                }
                let score = compat::filament_score(&meta, snap);
                debug!(
                    item = item.id,
                    "candidate {}: ready, filament score {score}", snap.printer.name
                );
                // `free` is in sort order, so the first best score wins ties.
                if best.is_none_or(|(_, s)| score > s) {
                    best = Some((idx, score));
                }
            }
            let Some((idx, score)) = best else {
                debug!(item = item.id, "fleet {}: no ready printer", item.file_name);
                continue;
            };
            let snap = free.remove(idx);
            debug!(
                item = item.id,
                "dispatch {} → {} (fleet, filament score {score})",
                item.file_name,
                snap.printer.name
            );
            if let Some(h) = self.claim_and_spawn(item, snap.printer.id).await {
                started.push(h);
            }
        }
        started
    }

    async fn meta(
        &self,
        cache: &mut HashMap<i64, Option<FileMeta>>,
        item: &QueueItem,
    ) -> Option<FileMeta> {
        // A multi-plate file is checked as the plate the item prints.
        if let Some(m) = cache.get(&item.file_id) {
            return m.as_ref().map(|m| m.for_plate(item.plate));
        }
        let m = match self.env.file_meta(item.file_id).await {
            Ok(m) => Some(m),
            Err(e) => {
                warn!(item = item.id, "queue item {}: {e}", item.file_name);
                let msg = format!("file unavailable: {e}");
                if repo::queue::transition(
                    &self.pool,
                    item.id,
                    QueueStatus::Waiting,
                    QueueStatus::Failed,
                    Some(&msg),
                )
                .await
                .unwrap_or(false)
                {
                    self.changed(item.printer_id);
                }
                None
            }
        };
        cache.insert(item.file_id, m.clone());
        m.map(|m| m.for_plate(item.plate))
    }

    async fn claim_and_spawn(
        self: &Arc<Self>,
        item: &QueueItem,
        printer_id: i64,
    ) -> Option<JoinHandle<()>> {
        match repo::queue::claim(&self.pool, item.id, printer_id).await {
            Ok(true) => {}
            Ok(false) => {
                debug!(item = item.id, "claim lost: item changed meanwhile");
                return None;
            }
            Err(e) => {
                warn!(item = item.id, "claim: {e}");
                return None;
            }
        }
        if item.printer_id.is_none() {
            self.changed(None);
        }
        let me = Arc::clone(self);
        let (id, file_id, plate) = (item.id, item.file_id, item.plate);
        Some(tokio::spawn(async move {
            if let Err(e) = me.dispatch(id, file_id, plate, printer_id).await {
                warn!(item = id, printer_id, "dispatch failed: {e}");
            }
        }))
    }

    /// Upload + start a claimed (sending) item. Stops before starting when the item
    /// was cancelled during the upload.
    async fn dispatch(
        &self,
        id: i64,
        file_id: i64,
        plate: Option<u32>,
        printer_id: i64,
    ) -> Result<(), AppError> {
        self.close_stale_before_start(printer_id).await;
        self.seen_running.lock().await.insert(printer_id, false);
        self.changed(Some(printer_id));
        let up = match self.env.upload(printer_id, file_id).await {
            Ok(u) => u,
            Err(e) => {
                let msg = e.to_string();
                repo::queue::transition(
                    &self.pool,
                    id,
                    QueueStatus::Sending,
                    QueueStatus::Failed,
                    Some(&msg),
                )
                .await?;
                self.changed(Some(printer_id));
                return Err(e);
            }
        };
        if !repo::queue::transition(
            &self.pool,
            id,
            QueueStatus::Sending,
            QueueStatus::Printing,
            None,
        )
        .await?
        {
            info!(
                item = id,
                printer_id, "queue item cancelled during upload; print not started"
            );
            self.changed(Some(printer_id));
            return Ok(());
        }
        if let Err(e) = self.env.start(printer_id, file_id, plate, &up.path).await {
            let msg = e.to_string();
            repo::queue::transition(
                &self.pool,
                id,
                QueueStatus::Printing,
                QueueStatus::Failed,
                Some(&msg),
            )
            .await?;
            self.changed(Some(printer_id));
            return Err(e);
        }
        repo::printer::set_plate_clear(&self.pool, printer_id, false).await?;
        self.job_sent(printer_id, file_id, &up.name).await;
        info!(item = id, printer_id, file = %up.name, path = %up.path, "queue: print started");
        self.changed(Some(printer_id));
        Ok(())
    }

    /// Mark printing items failed when their printer stayed idle and never printed.
    async fn fail_never_started(&self, board: &[QueueItem], snaps: &[PrinterSnapshot]) {
        let seen = self.seen_running.lock().await.clone();
        for item in board.iter().filter(|i| i.status == QueueStatus::Printing) {
            let Some(pid) = item.printer_id else { continue };
            let idle = snaps.iter().any(|s| {
                s.printer.id == pid
                    && s.status
                        .as_ref()
                        .is_some_and(|st| st.state == PrinterState::Idle)
            });
            let age = chrono::DateTime::parse_from_rfc3339(&item.updated_at)
                .map(|t| Utc::now().signed_duration_since(t))
                .ok()
                .and_then(|d| d.to_std().ok())
                .unwrap_or_default();
            if idle && !seen.get(&pid).copied().unwrap_or(false) && age > NEVER_STARTED_AFTER {
                warn!(
                    item = item.id,
                    printer_id = pid,
                    "printer idle and never seen printing"
                );
                let _ = repo::queue::transition(
                    &self.pool,
                    item.id,
                    QueueStatus::Printing,
                    QueueStatus::Failed,
                    Some("printer stayed idle; the print did not start (or ended unseen)"),
                )
                .await;
                self.changed(Some(pid));
            }
        }
        // Jobs Foreman started that never ran (Print now or queue).
        for snap in snaps {
            let pid = snap.printer.id;
            let idle = snap
                .status
                .as_ref()
                .is_some_and(|st| st.state == PrinterState::Idle);
            if !idle || seen.get(&pid).copied().unwrap_or(true) {
                continue;
            }
            let Ok(Some(job)) = repo::job::running_for_printer(&self.pool, pid).await else {
                continue;
            };
            let age = chrono::DateTime::parse_from_rfc3339(&job.started_at)
                .map(|t| Utc::now().signed_duration_since(t))
                .ok()
                .and_then(|d| d.to_std().ok())
                .unwrap_or_default();
            if age > NEVER_STARTED_AFTER {
                let st = PrinterStatus {
                    state: PrinterState::Idle,
                    print_end: Some(PrintEnd::Error),
                    print_message: Some("printer stayed idle; the print did not start".into()),
                    progress: Some(0.0),
                    ..Default::default()
                };
                let _ =
                    job_engine::job_ended(&self.pool, self.env.as_ref(), &self.bus_tx, pid, &st)
                        .await;
            }
        }
    }

    /// Track printer state. A print that ends (printing/paused → idle or error)
    /// finishes its queue item, closes the plate gate and raises Attention.
    /// Returns true when the loop should run (printer became idle / online).
    pub async fn on_status(&self, printer_id: i64, status: &PrinterStatus) -> bool {
        let prev = self
            .last_state
            .lock()
            .await
            .insert(printer_id, status.state.clone());
        let was_running = matches!(prev, Some(PrinterState::Printing | PrinterState::Paused));
        // First status after a restart, or back from offline: a job may have ended
        // while Foreman wasn't watching.
        let unseen = matches!(prev, None | Some(PrinterState::Offline));
        match status.state {
            PrinterState::Printing | PrinterState::Paused => {
                // Foreman sent a start command and waits for this: its job is the new one.
                let awaited =
                    self.seen_running.lock().await.insert(printer_id, true) == Some(false);
                if !was_running {
                    self.progress_steps.lock().await.remove(&printer_id);
                    if !awaited && !unseen {
                        // Seen idle, now printing, and a job is still open: it is an old one.
                        self.close_stale(printer_id).await;
                    }
                    if !awaited && unseen && self.running_job(printer_id).await.is_some() {
                        self.unverified.lock().await.insert(printer_id);
                    } else {
                        self.unverified.lock().await.remove(&printer_id);
                    }
                }
                let replaced = self.verify_reattached(printer_id, status).await;
                if !was_running || replaced {
                    self.print_started(printer_id, status).await;
                }
                self.record_evidence(printer_id, status).await;
                false
            }
            PrinterState::Idle | PrinterState::Error if was_running => {
                self.print_ended(printer_id, status).await;
                status.state == PrinterState::Idle
            }
            PrinterState::Idle | PrinterState::Error if unseen => {
                let Some(job) = self.running_job(printer_id).await else {
                    return status.state == PrinterState::Idle;
                };
                // Just sent by Foreman and not begun yet: `fail_never_started` watches it.
                if self.awaiting_start(printer_id).await && job_age(&job) < NEVER_STARTED_AFTER {
                    return false;
                }
                // The printer's own report counts only if it is about this job's file.
                let told = status.print_end.is_some()
                    && !other_print_name(&job.file_name, status.filename.as_deref());
                let finished = job.progress_confirmed.is_some_and(|p| p >= 0.95);
                if told || finished {
                    self.print_ended(printer_id, status).await;
                } else {
                    info!(
                        job = job.id,
                        printer_id, "job ended unseen; outcome unknown"
                    );
                    self.print_ended(printer_id, &unknown_end()).await;
                }
                status.state == PrinterState::Idle
            }
            PrinterState::Idle => prev != Some(PrinterState::Idle),
            _ => false,
        }
    }

    /// Printers whose status never reached the event listener: a driver that only
    /// publishes changes may have said "idle" before anyone listened. Their open job
    /// ended unseen.
    async fn catch_up(&self, snaps: &[PrinterSnapshot]) {
        for snap in snaps {
            let pid = snap.printer.id;
            let Some(st) = snap.status.as_ref() else {
                continue;
            };
            if matches!(st.state, PrinterState::Idle | PrinterState::Error)
                && !self.last_state.lock().await.contains_key(&pid)
                && self.running_job(pid).await.is_some()
                && self.on_status(pid, st).await
            {
                self.kick();
            }
        }
    }

    async fn awaiting_start(&self, printer_id: i64) -> bool {
        self.seen_running.lock().await.get(&printer_id) == Some(&false)
    }

    /// Back on a running print after a restart or an offline gap: is it still the job
    /// Foreman has open? When it clearly isn't, that job is closed (true: open a new one).
    async fn verify_reattached(&self, printer_id: i64, status: &PrinterStatus) -> bool {
        if !self.unverified.lock().await.contains(&printer_id) {
            return false;
        }
        let Some(job) = self.running_job(printer_id).await else {
            self.unverified.lock().await.remove(&printer_id);
            return false;
        };
        if another_print(&job, status) {
            self.unverified.lock().await.remove(&printer_id);
            self.close_stale(printer_id).await;
            return true;
        }
        // The first status after a reconnect may lack the name or the progress.
        if status.filename.is_some() && status.progress.is_some_and(|p| p > 0.0) {
            self.unverified.lock().await.remove(&printer_id);
        }
        false
    }

    /// Foreman is about to start a print: whatever job is open is an old one, unless a
    /// print began on the printer meanwhile (the start will fail; that job is live).
    async fn close_stale_before_start(&self, printer_id: i64) {
        let busy = matches!(
            self.last_state.lock().await.get(&printer_id),
            Some(PrinterState::Printing | PrinterState::Paused)
        );
        if !busy {
            self.close_stale(printer_id).await;
        }
    }

    /// Close an open job that can't be the print now on (or about to start on) the
    /// printer: how it ended is unknown. Its queue item and project plate follow. The
    /// plate gate is left alone, it belongs to the new print.
    async fn close_stale(&self, printer_id: i64) {
        let Some(job) = self.running_job(printer_id).await else {
            return;
        };
        warn!(
            job = job.id,
            printer_id,
            file = %job.file_name,
            "an old job was still open; closed with an unknown outcome"
        );
        let st = unknown_end();
        if let Err(e) =
            job_engine::job_ended(&self.pool, self.env.as_ref(), &self.bus_tx, printer_id, &st)
                .await
        {
            warn!(job = job.id, "close stale job: {e}");
        }
        self.env.forget_sent_slots(printer_id);
        self.progress_steps.lock().await.remove(&printer_id);
        let Some(item_id) = job.queue_item_id else {
            return;
        };
        let moved = repo::queue::transition(
            &self.pool,
            item_id,
            QueueStatus::Printing,
            QueueStatus::Failed,
            Some(ENDED_UNSEEN),
        )
        .await;
        if let (Ok(true), Ok(item)) = (moved, repo::queue::get(&self.pool, item_id).await) {
            if let Err(e) = crate::projects::print_ended(
                &self.pool,
                &item,
                JobEnd::Error,
                Some(job.id),
                &job.printer_name,
            )
            .await
            {
                warn!(item = item_id, "project plate update: {e}");
            }
        }
        self.changed(Some(printer_id));
    }

    /// Filament evidence on the running job (doc 11): the last confirmed progress,
    /// in whole percent steps, and the host's per-tool estimate once it reports one.
    async fn record_evidence(&self, printer_id: i64, status: &PrinterStatus) {
        let p = status.progress.map(|p| p.clamp(0.0, 1.0));
        let step = p.map(|p| (p * 100.0).floor() as i64).unwrap_or(-1);
        let (new_step, new_estimate) = {
            let mut steps = self.progress_steps.lock().await;
            let prev = steps.insert(printer_id, (step, status.tool_estimates_mm.clone()));
            match prev {
                Some((s, est)) => (s != step, est != status.tool_estimates_mm),
                None => (true, true),
            }
        };
        if let (Some(p), true) = (p, new_step) {
            if let Err(e) = repo::job::record_progress(&self.pool, printer_id, p).await {
                debug!(printer_id, "record progress: {e}");
            }
            // Foreman is this job's reporter: deduct live as progress moves.
            if let Err(e) = crate::usage_engine::on_progress(
                &self.pool,
                self.env.as_ref(),
                printer_id,
                p,
                &status.tool_progress,
            )
            .await
            {
                debug!(printer_id, "live deduction: {e}");
            }
        }
        if new_estimate && !status.tool_estimates_mm.is_empty() {
            if let Err(e) =
                repo::job::record_tool_estimates(&self.pool, printer_id, &status.tool_estimates_mm)
                    .await
            {
                debug!(printer_id, "record tool estimates: {e}");
            }
        }
    }

    async fn running_job(&self, printer_id: i64) -> Option<Job> {
        repo::job::running_for_printer(&self.pool, printer_id)
            .await
            .ok()
            .flatten()
    }

    /// A print began (sent by Foreman or started on the printer): open its job
    /// unless one is already running (restart / back online mid-print).
    async fn print_started(&self, printer_id: i64, status: &PrinterStatus) {
        let item = repo::queue::active_for_printer(&self.pool, printer_id)
            .await
            .ok()
            .flatten()
            .filter(|i| i.status == QueueStatus::Printing);
        if let Err(e) = job_engine::job_started(
            &self.pool,
            self.env.as_ref(),
            &self.bus_tx,
            printer_id,
            None,
            status.filename.as_deref(),
            item.as_ref(),
        )
        .await
        {
            warn!(printer_id, "job start: {e}");
        }
    }

    /// Print now is about to send a start command: watch whether the printer
    /// actually starts (a job that never runs is closed as an error).
    /// `untracked`: sent "without a spool" (no spool on the job, nothing deducted).
    pub async fn expect_start(&self, printer_id: i64, slots: Vec<(u32, u32)>, untracked: bool) {
        self.close_stale_before_start(printer_id).await;
        self.seen_running.lock().await.insert(printer_id, false);
        self.env.record_sent_slots(printer_id, slots);
        self.env.record_untracked(printer_id, untracked);
    }

    /// Foreman just sent the start command: open the job with the Library file.
    pub async fn job_sent(&self, printer_id: i64, file_id: i64, name: &str) {
        let item = repo::queue::active_for_printer(&self.pool, printer_id)
            .await
            .ok()
            .flatten()
            .filter(|i| i.status == QueueStatus::Printing);
        if let Err(e) = job_engine::job_started(
            &self.pool,
            self.env.as_ref(),
            &self.bus_tx,
            printer_id,
            Some(file_id),
            Some(name),
            item.as_ref(),
        )
        .await
        {
            warn!(printer_id, "job start: {e}");
        }
    }

    async fn print_ended(&self, printer_id: i64, status: &PrinterStatus) {
        let end = job_engine::end_of(status);
        let item = repo::queue::active_for_printer(&self.pool, printer_id)
            .await
            .ok()
            .flatten()
            .filter(|i| i.status == QueueStatus::Printing);
        if let Some(item) = &item {
            let (to, err) = match end {
                JobEnd::Cancelled => (QueueStatus::Cancelled, None),
                JobEnd::Error if status.print_end_guessed => {
                    (QueueStatus::Failed, status.print_message.as_deref())
                }
                JobEnd::Error => (QueueStatus::Failed, Some("printer reported an error")),
                _ => (QueueStatus::Done, None),
            };
            let _ =
                repo::queue::transition(&self.pool, item.id, QueueStatus::Printing, to, err).await;
            info!(
                item = item.id,
                printer_id,
                end = end.as_str(),
                "queue item finished"
            );
        }
        let job = match job_engine::job_ended(
            &self.pool,
            self.env.as_ref(),
            &self.bus_tx,
            printer_id,
            status,
        )
        .await
        {
            Ok(j) => j,
            Err(e) => {
                warn!(printer_id, "job end: {e}");
                None
            }
        };
        self.env.forget_sent_slots(printer_id);
        // W9: a finished print counts for its project plate (and may close the project).
        if let Some(item) = &item {
            let printer_name = repo::printer::get(&self.pool, printer_id)
                .await
                .map(|p| p.name)
                .unwrap_or_else(|_| format!("printer {printer_id}"));
            if let Err(e) = crate::projects::print_ended(
                &self.pool,
                item,
                end,
                job.as_ref().map(|j| j.id),
                &printer_name,
            )
            .await
            {
                warn!(item = item.id, "project plate update: {e}");
            }
        }
        if let Err(e) = repo::printer::set_plate_clear(&self.pool, printer_id, false).await {
            warn!(printer_id, "set plate_clear false: {e}");
        }
        self.raise_plate_attention(
            printer_id,
            status,
            item.as_ref(),
            end,
            job.as_ref().map(|j| j.id),
        )
        .await;
        self.changed(Some(printer_id));
    }

    async fn raise_plate_attention(
        &self,
        printer_id: i64,
        status: &PrinterStatus,
        item: Option<&QueueItem>,
        end: JobEnd,
        job_id: Option<i64>,
    ) {
        match repo::attention::get_active_by_printer_kind(&self.pool, printer_id, PLATE_ATTENTION)
            .await
        {
            Ok(Some(a)) => {
                // Still uncleared from an earlier print: point it at the newest job.
                if let Some(j) = job_id {
                    let _ = repo::attention::set_job(&self.pool, a.id, j).await;
                }
                return;
            }
            Ok(None) => {}
            Err(e) => {
                warn!(printer_id, "plate attention lookup: {e}");
                return;
            }
        }
        let name = repo::printer::get(&self.pool, printer_id)
            .await
            .map(|p| p.name)
            .unwrap_or_else(|_| format!("Printer {printer_id}"));
        let title = match end {
            JobEnd::Cancelled => format!("{name}: print cancelled — clear the plate"),
            JobEnd::Error if status.print_end_guessed => {
                format!("{name}: print ended, outcome unknown — check and clear the plate")
            }
            JobEnd::Error => format!("{name}: print stopped with an error — clear the plate"),
            _ => format!("{name}: print finished — clear the plate"),
        };
        let file = status
            .filename
            .clone()
            .or_else(|| item.map(|i| i.file_name.clone()));
        let body = file.map(|f| format!("{f} · the queue waits until the plate is cleared"));
        match repo::attention::raise(
            &self.pool,
            Some(printer_id),
            PLATE_ATTENTION,
            &title,
            body.as_deref(),
        )
        .await
        {
            Ok(None) => {}
            Ok(Some(raised)) => {
                let created = raised.created;
                let a = raised.item;
                if let Some(j) = job_id {
                    let _ = repo::attention::set_job(&self.pool, a.id, j).await;
                }
                let _ = self.bus_tx.send(ServerEvent::attention_raised(
                    created,
                    AttentionItemEvent {
                        id: a.id,
                        printer_id: Some(printer_id),
                        kind: PLATE_ATTENTION.into(),
                        title: a.title,
                        body: a.body,
                    },
                ));
            }
            Err(e) => warn!(printer_id, "raise plate attention: {e}"),
        }
    }

    /// Hold the scheduling lock (Print now holds it so no tick dispatches meanwhile).
    pub async fn hold(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.tick_lock.lock().await
    }

    /// "Plate cleared": open the plate gate, close the Attention item, run the loop.
    pub async fn plate_cleared(&self, printer_id: i64) -> Result<(), AppError> {
        repo::printer::get(&self.pool, printer_id).await?;
        repo::printer::set_plate_clear(&self.pool, printer_id, true).await?;
        self.clear_plate_attention(printer_id).await?;
        info!(printer_id, "plate cleared");
        self.queue_changed(Some(printer_id));
        Ok(())
    }

    /// Close the printer's open "clear the plate" Attention items.
    pub async fn clear_plate_attention(&self, printer_id: i64) -> Result<(), AppError> {
        while let Some(a) =
            repo::attention::get_active_by_printer_kind(&self.pool, printer_id, PLATE_ATTENTION)
                .await?
        {
            repo::attention::dismiss(&self.pool, a.id).await?;
            let _ = self.bus_tx.send(ServerEvent::AttentionCleared {
                item_id: a.id,
                printer_id: Some(printer_id),
            });
        }
        Ok(())
    }

    /// "Start next now" on one printer: its queue head, else the first fleet item it
    /// can print. Ignores `auto_start_from_queue`; the plate must be clear or
    /// confirmed. `dry_run` uploads and stops before the start command; the item
    /// stays waiting.
    pub async fn start_next(
        self: &Arc<Self>,
        printer_id: i64,
        plate_confirm: bool,
        dry_run: bool,
    ) -> Result<StartNext, AppError> {
        let _guard = self.tick_lock.lock().await;
        if let Some(a) = repo::queue::active_for_printer(&self.pool, printer_id).await? {
            return Err(AppError::InvalidInput(format!(
                "printer already has a job: {} is {}",
                a.file_name,
                a.status.as_str()
            )));
        }
        let mut snap = self
            .env
            .snapshots()
            .await
            .into_iter()
            .find(|s| s.printer.id == printer_id)
            .ok_or_else(|| AppError::NotFound(format!("printer {printer_id}")))?;
        if let Some(reason) = compat::control_unsupported(&snap.printer, snap.reach) {
            return Err(AppError::InvalidInput(reason.into()));
        }
        if plate_confirm {
            snap.printer.plate_clear = true;
        }
        let own = repo::queue::list_waiting(&self.pool, Some(printer_id)).await?;
        let candidates = if own.is_empty() {
            repo::queue::list_waiting(&self.pool, None).await?
        } else {
            own.into_iter().take(1).collect()
        };
        if candidates.is_empty() {
            return Err(AppError::InvalidInput(
                "nothing queued for this printer".into(),
            ));
        }
        let mut last_reason = String::new();
        let mut pick = None;
        for item in candidates {
            let meta = self
                .env
                .file_meta(item.file_id)
                .await?
                .for_plate(item.plate);
            let v = compat::check(&meta, &snap);
            if v.verdict == Verdict::Ready {
                pick = Some(item);
                break;
            }
            debug!(
                item = item.id,
                "start next: skipped {}: {:?} ({})", snap.printer.name, v.verdict, v.reason
            );
            last_reason = format!("{}: {}", item.file_name, v.reason);
        }
        let item = pick
            .ok_or_else(|| AppError::InvalidInput(format!("printer not ready ({last_reason})")))?;

        if dry_run {
            let name = self.env.upload(printer_id, item.file_id).await?.name;
            info!(item = item.id, printer_id, file = %name, "start next dry run: uploaded, start skipped");
            return Ok(StartNext {
                item_id: item.id,
                file: name.clone(),
                dry_run: true,
                message: format!(
                    "Dry run: uploaded {name} to {}; would start it (start command not sent). It stays queued.",
                    snap.printer.name
                ),
            });
        }
        if plate_confirm {
            repo::printer::set_plate_clear(&self.pool, printer_id, true).await?;
        }
        if !repo::queue::claim(&self.pool, item.id, printer_id).await? {
            return Err(AppError::InvalidInput(
                "item changed meanwhile; try again".into(),
            ));
        }
        if item.printer_id.is_none() {
            self.changed(None);
        }
        self.dispatch(item.id, item.file_id, item.plate, printer_id)
            .await?;
        Ok(StartNext {
            item_id: item.id,
            file: item.file_name.clone(),
            dry_run: false,
            message: format!("Printing {} on {}", item.file_name, snap.printer.name),
        })
    }
}
