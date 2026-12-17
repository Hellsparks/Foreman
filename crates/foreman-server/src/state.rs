//! Shared application state for all axum handlers.

use std::sync::Arc;

use foreman_core::{db::ForemanDb, events::ServerEvent, library::LibraryStore, secrets::SecretBox};
use tokio::sync::broadcast;

use crate::{
    auth::{AuthState, ServerInfo},
    driver_manager::DriverManager,
    scheduler::Scheduler,
    ssh_pool::SshPool,
    transfers::Transfers,
};

/// Shared state available to all route handlers via `State<AppState>`.
#[derive(Clone)]
pub struct AppState {
    pub foreman_db: ForemanDb,
    pub bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    pub driver_manager: Arc<DriverManager>,
    /// Shared HTTP client for proxying snapshot URLs.
    pub http_client: reqwest::Client,
    /// The Foreman SSH identity: (private key, OpenSSH public key string).
    pub ssh_identity: Arc<(Arc<russh::keys::PrivateKey>, String)>,
    /// Seals/opens secrets stored in the DB (SSH passwords).
    pub secrets: Arc<SecretBox>,
    /// Pooled SSH/SFTP sessions, one per printer.
    pub ssh_pool: Arc<SshPool>,
    /// Setup code + login rate limiting.
    pub auth: Arc<AuthState>,
    /// Server identity and bind facts.
    pub info: Arc<ServerInfo>,
    /// Library files, index and parsed facts.
    pub library: Arc<LibraryStore>,
    /// Copy/move jobs between the Library and printers.
    pub transfers: Arc<Transfers>,
    /// Printer queues + fleet queue dispatcher.
    pub scheduler: Arc<Scheduler>,
    /// The built-in Spoolman and the filament tracking mode: `spools()` for spool
    /// behaviour (None while tracking is Off), `store()` for the records.
    pub tracking: Arc<crate::tracking::Tracking>,
    /// Server data directory; theme fonts and custom.css are served from it.
    pub data_dir: std::path::PathBuf,
    /// `FOREMAN__DRIVERS_ENABLED`: false = never connect to printers (setup scans show
    /// sample printers, added printers stay offline).
    pub drivers_enabled: bool,
    /// Bambu Cloud sign-ins held per account, and the cloud HTTP client (doc 07 §B).
    pub bambu: Arc<crate::api::bambu_accounts::BambuSignins>,
    /// Which Klipper printers have a Mainsail/Fluidd web UI, and where.
    pub native_ui: Arc<crate::native_ui::NativeUiCache>,
    /// The Open Filament Database, searched next to SpoolmanDB.
    pub(crate) ofd: Arc<crate::ofd::Ofd>,
    /// Web Push keys and sender.
    pub(crate) push: Arc<crate::push::Push>,
    /// OrcaSlicer: the backend, presets and slice jobs.
    pub slicing: Arc<crate::slicing::Slicing>,
    /// Models tab: MakerWorld + Printables adapters, image proxy (doc 24).
    pub models_web: Arc<crate::models_web::ModelsWeb>,
}
