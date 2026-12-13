//! Shared application state threaded through axum handlers.

use std::sync::Arc;

use tokio::sync::broadcast;

use crate::{
    catalogue::Catalogue,
    config::SpoolmanConfig,
    db::{backup::Rotation, Db},
    ws::{BroadcastEvent, ScanBroadcastEvent, ScanRelay},
};

/// Told about weight changes that arrive through the HTTP API (the host's Spoolman
/// plugin calling `/use`, a client editing the weight), so the host application can keep
/// its own usage ledger. Not called for changes the application makes itself.
pub trait UsageHook: Send + Sync {
    /// `PUT /spool/{id}/use`: the spool's used weight went from `before` to `after`.
    fn used(&self, spool_id: i64, before: f64, after: f64);
    /// The weight was set directly (`PATCH` with `remaining_weight`/`used_weight`, or
    /// `PUT /spool/{id}/measure`): used weight went from `before` to `after`.
    fn set(&self, spool_id: i64, before: f64, after: f64);
}

/// Holder for the optional [`UsageHook`].
#[derive(Clone, Default)]
pub struct UsageHookSlot(Arc<std::sync::RwLock<Option<Arc<dyn UsageHook>>>>);

impl std::fmt::Debug for UsageHookSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UsageHookSlot")
    }
}

impl UsageHookSlot {
    pub fn install(&self, hook: Arc<dyn UsageHook>) {
        if let Ok(mut g) = self.0.write() {
            *g = Some(hook);
        }
    }

    fn current(&self) -> Option<Arc<dyn UsageHook>> {
        self.0.read().ok().and_then(|g| g.clone())
    }

    pub fn used(&self, spool_id: i64, before: f64, after: f64) {
        if let Some(h) = self.current() {
            h.used(spool_id, before, after);
        }
    }

    pub fn set(&self, spool_id: i64, before: f64, after: f64) {
        if let Some(h) = self.current() {
            h.set(spool_id, before, after);
        }
    }
}

/// Shared state passed to every handler via `axum::extract::State`.
#[derive(Clone, Debug)]
pub struct AppState {
    pub db: Arc<Db>,
    pub config: Arc<SpoolmanConfig>,
    /// Weight changes through the API are reported here (see [`UsageHook`]).
    pub usage_hook: UsageHookSlot,
    /// Broadcast channel for entity events (vendor/filament/spool added/updated/deleted).
    pub event_tx: broadcast::Sender<BroadcastEvent>,
    /// Broadcast channel for tag scan relay events.
    pub scan_tx: broadcast::Sender<ScanBroadcastEvent>,
    /// In-memory reader registry for the scan relay.
    pub scan_relay: ScanRelay,
    /// Rate limit for `POST /backup`.
    pub backups: Rotation,
    /// The external filament catalogue (SpoolmanDB).
    pub catalogue: Arc<Catalogue>,
}

impl AppState {
    pub fn new(db: Db, config: SpoolmanConfig) -> Self {
        let (event_tx, _) = broadcast::channel(128);
        let (scan_tx, _) = broadcast::channel(128);
        AppState {
            db: Arc::new(db),
            catalogue: Arc::new(Catalogue::from_env(&config.data_dir)),
            config: Arc::new(config),
            usage_hook: UsageHookSlot::default(),
            event_tx,
            scan_tx,
            scan_relay: ScanRelay::default(),
            backups: Rotation::default(),
        }
    }
}
