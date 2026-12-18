mod ams_engine;
#[cfg(test)]
mod ams_tests;
mod ams_write;
mod api;
mod auth;
#[cfg(test)]
mod auth_api_tests;
mod backup;
#[cfg(test)]
mod backup_tests;
#[cfg(test)]
mod bambu_accounts_tests;
mod bambu_camera;
mod bambu_send;
mod bambu_video;
mod calibration;
#[cfg(test)]
mod calibration_tests;
#[cfg(test)]
mod cloud_mode_tests;
pub mod config;
pub mod discovery;
mod driver_manager;
mod exports;
#[cfg(test)]
mod exports_tests;
mod external_catalogue;
mod filaments;
#[cfg(test)]
mod filaments_tests;
mod host_link;
mod inventory;
#[cfg(test)]
mod inventory_tests;
mod job_engine;
mod maintenance;
#[cfg(test)]
mod maintenance_tests;
mod mcp;
#[cfg(test)]
mod mcp_tests;
mod models_web;
#[cfg(test)]
mod models_web_tests;
mod native_ui;
mod net;
mod ofd;
mod printer_dialogs;
mod projects;
#[cfg(test)]
mod projects_tests;
#[cfg(test)]
mod prusa_connect_tests;
mod push;
mod remote_access;
mod route_perms;
#[cfg(test)]
mod route_perms_tests;
mod scheduler;
#[cfg(test)]
mod scheduler_tests;
mod search;
#[cfg(test)]
mod search_tests;
pub mod setup;
#[cfg(test)]
mod setup_tests;
mod shaketune;
#[cfg(test)]
mod shaketune_tests;
mod slicing;
#[cfg(test)]
mod slicing_tests;
mod spools;
#[cfg(test)]
mod spools_tests;
mod ssh_pool;
mod state;
mod theme_files;
#[cfg(test)]
mod theme_files_tests;
#[cfg(test)]
mod themes_tests;
pub mod tracking;
#[cfg(test)]
mod transfer_tests;
mod transfers;
pub mod usage_engine;

use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{delete, get, get_service, patch, post, put},
    Extension, Router,
};
use foreman_core::{db::ForemanDb, events::ServerEvent, repo};
use spoolman_rs::{
    config::SpoolmanConfig,
    db::{extra_field, Db as SpoolmanDb},
    state::AppState as SpoolmanState,
};
use std::{
    future::IntoFuture as _,
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    signal,
    sync::{broadcast, oneshot, watch},
};
use tower_http::{
    compression::{CompressionLayer, CompressionLevel},
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing::{info, warn};

use driver_manager::DriverManager;
use state::AppState;

/// G-code view toolpaths are tens of MB and halve gzipped; over Wi-Fi the transfer
/// is the slow part, so gzip at the fastest level.
fn toolpath_gzip() -> CompressionLayer {
    CompressionLayer::new()
        .gzip(true)
        .no_br()
        .no_deflate()
        .no_zstd()
        .quality(CompressionLevel::Fastest)
}

/// Start the Foreman HTTP server and serve until a shutdown signal is received.
///
/// The caller is responsible for initialising a tracing subscriber before
/// calling this function.
pub async fn serve(cfg: config::ServerConfig) -> anyhow::Result<()> {
    serve_with(cfg, None).await
}

/// Git commit this binary was built from.
pub use api::health::GIT_COMMIT;

/// In-process access for the desktop app (Mode A) to the server it embeds.
#[derive(Clone)]
pub struct LocalHandle {
    pool: sqlx::SqlitePool,
    auth: Arc<auth::AuthState>,
    info: Arc<auth::ServerInfo>,
    stop: tokio_util::sync::CancellationToken,
    pub port: u16,
}

impl LocalHandle {
    /// The setup code while no admin exists (so the app can prefill it).
    pub fn setup_code(&self) -> Option<String> {
        let slot = self.auth.setup_code.lock().ok()?;
        slot.as_ref()?.current(Instant::now()).map(str::to_owned)
    }

    /// A session token for this app; works before an admin exists (audit user "local").
    pub async fn app_token(&self) -> anyhow::Result<String> {
        let (token, _) = foreman_core::auth::create_session(
            &self.pool,
            auth::REMEMBER_TTL_SECS,
            Some("127.0.0.1"),
            Some("foreman-desktop"),
        )
        .await?;
        Ok(token)
    }

    /// Host the HTTP listener is bound to right now (`127.0.0.1` until "Let other
    /// devices connect", then `0.0.0.0` or the configured host).
    pub fn bound_host(&self) -> String {
        self.info.bound_host()
    }

    /// `ip:port` addresses other devices can use; empty while bound to loopback only.
    pub fn lan_addresses(&self) -> Vec<String> {
        let host = self.bound_host();
        if auth::is_loopback(&host) {
            return Vec::new();
        }
        match host.parse::<std::net::IpAddr>() {
            Ok(ip) if !ip.is_unspecified() => vec![format!("{ip}:{}", self.port)],
            _ => net::interface_ips()
                .into_iter()
                .map(|(_, ip)| format!("{ip}:{}", self.port))
                .collect(),
        }
    }

    /// Ask the server to stop: listeners close (Foreman and Spoolman), then the
    /// databases are closed and [`serve_with`] returns.
    pub fn stop(&self) {
        self.stop.cancel();
    }
}

/// [`serve`], optionally handing a [`LocalHandle`] to the caller once the server is up.
pub async fn serve_with(
    cfg: config::ServerConfig,
    ready: Option<oneshot::Sender<LocalHandle>>,
) -> anyhow::Result<()> {
    info!(
        port = cfg.port,
        host = %cfg.host,
        data_dir = %cfg.data_dir.display(),
        db_url = cfg.db_url.as_deref().unwrap_or("(none)"),
        commit = api::health::GIT_COMMIT,
        built_at = %api::health::built_at(),
        "foreman-server starting"
    );

    // Ensure data dir exists.
    if let Err(err) = std::fs::create_dir_all(&cfg.data_dir) {
        warn!(
            "could not create data dir {}: {err}",
            cfg.data_dir.display()
        );
    }

    // A restore staged before the last restart is applied before any DB is opened.
    let restore_outcome = {
        let src = backup::Sources {
            data_dir: cfg.data_dir.clone(),
            spoolman_db: spoolman_sqlite_path(&cfg),
        };
        match backup::apply_pending(&src).await {
            Ok(Some(a)) => {
                info!(created = %a.manifest.created_at, snapshot = ?a.snapshot, "backup restored");
                Some(Ok(a))
            }
            Ok(None) => None,
            Err(e) => {
                tracing::error!("restore failed: {e}");
                Some(Err(e.to_string()))
            }
        }
    };

    // Open (or create) the Foreman-native SQLite database.
    let foreman_db_path = cfg.data_dir.join("foreman.db");
    let foreman_db = ForemanDb::connect(&foreman_db_path).await?;
    info!(path = %foreman_db_path.display(), "foreman db ready");

    // Auth bootstrap: setup code when there is no admin yet, then the bind rule.
    let has_admin = foreman_core::auth::has_admin(&foreman_db.pool).await?;
    let auth_state = Arc::new(auth::AuthState::default());
    if !has_admin {
        let code = foreman_core::auth::generate_setup_code()?;
        info!(
            "No admin account yet. Setup code: {code} (single use, valid 24 h). \
             Open the app or http://<this machine>:{} and enter it to create the admin. \
             Until then only /api/health, /api/info and /api/auth/setup answer.",
            cfg.port
        );
        if let Ok(mut slot) = auth_state.setup_code.lock() {
            *slot = Some(auth::SetupCode::new(code, std::time::Instant::now()));
        }
    }
    let allow_lan = repo::setting::get(&foreman_db.pool, api::auth::SETTING_ALLOW_LAN)
        .await?
        .is_some_and(|v| v == "true");
    let bind_host = auth::effective_bind_host(&cfg.host, has_admin, cfg.desktop_mode, allow_lan);
    let hostname = net::hostname();
    let has_tailscale = net::interface_ips()
        .iter()
        .any(|(_, ip)| net::is_tailscale(*ip));
    let magic_dns = if has_tailscale {
        net::magic_dns_name().await
    } else {
        None
    };
    let (bind_tx, mut bind_rx) = watch::channel(bind_host);
    let server_info = Arc::new(auth::ServerInfo {
        server_id: server_id(&foreman_db).await?,
        version: env!("CARGO_PKG_VERSION"),
        desktop_mode: cfg.desktop_mode,
        configured_host: cfg.host.clone(),
        port: cfg.port,
        hostname,
        magic_dns,
        bind: bind_tx,
    });
    {
        let db = foreman_db.pool.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                let now = chrono::Utc::now().timestamp();
                if let Err(e) = foreman_core::auth::purge_expired_sessions(&db, now).await {
                    warn!("purge expired sessions: {e}");
                }
                if let Err(e) = foreman_core::users::purge_links(&db).await {
                    warn!("purge old invite links: {e}");
                }
                if let Err(e) = repo::audit_event::purge_old(&db).await {
                    warn!("purge old audit events: {e}");
                }
            }
        });
    }

    // Broadcast bus — 256-slot ring buffer.
    let (tx, _) = broadcast::channel::<ServerEvent>(256);
    let tx = Arc::new(tx);

    // Heartbeat task: publish a heartbeat every 10 s.
    {
        let tx = Arc::clone(&tx);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10));
            loop {
                interval.tick().await;
                let _ = tx.send(ServerEvent::heartbeat());
            }
        });
    }

    // Secrets master key lives next to the DB, outside it.
    let secrets = Arc::new(foreman_core::secrets::SecretBox::load_or_create(
        &cfg.data_dir.join("secret.key"),
    )?);

    // Phone notifications: listening before the drivers raise their first item.
    let push = Arc::new(push::Push::new(
        foreman_db.pool.clone(),
        Arc::clone(&secrets),
        std::env::var("FOREMAN_PUSH_TEST_ORIGIN").ok(),
    ));
    push::start(Arc::clone(&push), &tx);
    // Likewise Shake&Tune results, reported when a printer connects.
    let shaketune_changes = shaketune::watch(tx.subscribe());

    // Driver manager: load printers from DB and spawn drivers.
    let driver_manager = DriverManager::new(Arc::clone(&tx), foreman_db.pool.clone());
    if cfg.drivers_enabled {
        // Bambu Cloud: one MQTT connection per account with linked printers (doc 07 §B).
        let hub = foreman_core::drivers::bambu_cloud::CloudHub::new(
            foreman_db.pool.clone(),
            Arc::clone(&secrets),
            foreman_core::bambu_cloud::BambuCloud::new()?,
            Arc::clone(&tx),
        );
        if let Err(e) = hub.sync().await {
            warn!("bambu cloud: initial sync failed: {e}");
        }
        driver_manager.set_cloud(hub).await;
        driver_manager.start_all(&foreman_db.pool).await;
    } else {
        warn!("printer drivers disabled (FOREMAN__DRIVERS_ENABLED=false): every printer stays offline");
    }

    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_default();
    // SSH identity: generated once, stored encrypted in `setting`.
    let (ssh_key, ssh_pub) =
        foreman_core::ssh_client::ensure_identity(&foreman_db.pool, &secrets).await?;
    info!(pub_key = %ssh_pub, "SSH identity ready");
    let ssh_identity = Arc::new((ssh_key, ssh_pub));

    let ssh_pool = Arc::new(ssh_pool::SshPool::default());
    {
        let ssh_pool = Arc::clone(&ssh_pool);
        let db = foreman_db.pool.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                ssh_pool.reap(&db).await;
            }
        });
    }

    let library = Arc::new(foreman_core::library::LibraryStore::new(
        &cfg.data_dir,
        foreman_db.pool.clone(),
    )?);
    let transfers = transfers::Transfers::new(
        Arc::clone(&library),
        driver_manager.clone(),
        Arc::clone(&tx),
    );

    let spoolman = Arc::new(std::sync::OnceLock::new());
    let tracking = Arc::new(tracking::Tracking::new(
        tracking::load_mode(&foreman_db.pool).await?,
        Arc::clone(&spoolman),
    ));
    let scheduler = scheduler::Scheduler::new(
        foreman_db.pool.clone(),
        Arc::clone(&tx),
        Arc::new(scheduler::LiveEnv {
            pool: foreman_db.pool.clone(),
            drivers: driver_manager.clone(),
            library: Arc::clone(&library),
            tracking: Arc::clone(&tracking),
            sent_slots: Default::default(),
            untracked: Default::default(),
        }),
    );
    scheduler.spawn();
    host_link::spawn(
        foreman_db.pool.clone(),
        Arc::clone(&tx),
        driver_manager.clone(),
        Arc::clone(&tracking),
    );

    // Maintenance: re-check every task at startup and hourly (calendar intervals
    // come due without a print; job counters are re-checked when each job ends).
    {
        let pool = foreman_db.pool.clone();
        let tx = Arc::clone(&tx);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                maintenance::evaluate_all(&pool, &tx).await;
            }
        });
    }

    let app_state = AppState {
        foreman_db,
        bus_tx: Arc::clone(&tx),
        driver_manager,
        http_client,
        ssh_identity,
        secrets,
        ssh_pool,
        auth: auth_state,
        info: server_info,
        library,
        transfers,
        scheduler,
        tracking: Arc::clone(&tracking),
        data_dir: cfg.data_dir.clone(),
        drivers_enabled: cfg.drivers_enabled,
        bambu: Arc::new(api::bambu_accounts::BambuSignins::new()?),
        native_ui: Arc::default(),
        ofd: Arc::new(ofd::Ofd::from_env(&cfg.data_dir)),
        push,
        slicing: Arc::new(slicing::Slicing::new(&cfg.data_dir, Arc::clone(&tx))),
        models_web: Arc::new(models_web::ModelsWeb::new(&cfg.data_dir)?),
    };
    slicing::spawn_scan(&app_state);
    shaketune::start(app_state.clone(), shaketune_changes);
    // Foreman's side of printer dialogs (a Prusa "wrong filament" check) in their
    // Attention items.
    app_state
        .driver_manager
        .set_dialog_context(Arc::new(printer_dialogs::ForemanDialogContext::new(
            app_state.clone(),
        )))
        .await;

    // Library: catch up with files added/removed on disk, then purge old trash daily.
    {
        let state = app_state.clone();
        tokio::spawn(async move {
            if let Err(e) = state.library.rebuild_index().await {
                warn!("library index rebuild failed: {e}");
            }
            if let Err(e) = state.library.reparse_missing_slots().await {
                warn!("library slot re-parse failed: {e}");
            }
            if let Err(e) = state.library.redraw_stl_thumbs().await {
                warn!("library STL picture redraw failed: {e}");
            }
            let mut interval = tokio::time::interval(Duration::from_secs(24 * 3600));
            loop {
                interval.tick().await;
                let days = api::library::trash_days(&state).await;
                if let Err(e) = state.library.purge_trash(days).await {
                    warn!("library trash purge failed: {e}");
                }
            }
        });
    }

    let frontend_dist = cfg.resolve_frontend_dir();
    if !frontend_dist.join("index.html").is_file() {
        warn!(
            "web UI not found at {} (set FOREMAN__FRONTEND_DIR); serving the API only",
            frontend_dist.display()
        );
    }
    let app = build_router(app_state.clone(), frontend_dist);

    let stop = tokio_util::sync::CancellationToken::new();
    tracking.set_shutdown(stop.clone());
    spawn_spoolman(&cfg, &spoolman).await;
    if cfg.spoolman_enabled {
        app_state.ofd.start_sync(app_state.foreman_db.clone());
    }
    // The usage ledger: settle what a restart interrupted, listen to the Spoolman API.
    usage_engine::start(
        app_state.foreman_db.pool.clone(),
        Arc::new(scheduler::LiveEnv {
            pool: app_state.foreman_db.pool.clone(),
            drivers: app_state.driver_manager.clone(),
            library: Arc::clone(&app_state.library),
            tracking: Arc::clone(&tracking),
            sent_slots: Default::default(),
            untracked: Default::default(),
        }),
        spoolman.get().cloned(),
        Arc::clone(&tx),
    );
    ams_engine::start(
        app_state.foreman_db.pool.clone(),
        Arc::clone(&tracking),
        Arc::clone(&tx),
    );
    ams_write::start(app_state.clone());
    match tracking::serve_api(&app_state.foreman_db.pool, tracking.mode()).await {
        Ok(true) if spoolman.get().is_some() => {
            info!(
                "Spoolman-compatible API is unauthenticated by design (Moonraker and slicers expect that)"
            );
            if let Err(e) = tracking.serve_api(true).await {
                warn!("spoolman-rs API: {e}");
            }
        }
        Ok(_) => info!(
            mode = tracking.mode().as_str(),
            "Spoolman API not served (Settings → Filament)"
        ),
        Err(e) => warn!("filament.serve_api: {e}"),
    }

    if let Some(outcome) = restore_outcome {
        api::backup::report_restore(&app_state, outcome).await;
    }
    api::backup::spawn_schedule(app_state.clone());

    let mut ready = ready;
    let handle = LocalHandle {
        pool: app_state.foreman_db.pool.clone(),
        auth: Arc::clone(&app_state.auth),
        info: Arc::clone(&app_state.info),
        stop: stop.clone(),
        port: cfg.port,
    };

    // Serve; when the bind host changes (admin created, LAN toggle, rename) move the
    // listener without touching drivers or open connections.
    let mut shutdown = std::pin::pin!(shutdown_signal());
    loop {
        let host = bind_rx.borrow_and_update().clone();
        let addr: SocketAddr = format!("{host}:{}", cfg.port)
            .parse()
            .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], cfg.port)));
        let listeners = bind_listeners(&host, cfg.port).await?;
        for (a, _) in &listeners {
            info!("listening on http://{a}");
        }
        info!("health: http://{addr}/api/health");
        info!("events: ws://{addr}/ws/events");
        if let Some(tx) = ready.take() {
            let _ = tx.send(handle.clone());
        }

        let _announcer = if auth::is_loopback(&host) {
            None
        } else {
            let ips: Vec<_> = match addr.ip() {
                std::net::IpAddr::V4(v4) if !v4.is_unspecified() => vec![v4],
                _ => net::interface_ips().into_iter().map(|(_, ip)| ip).collect(),
            };
            let pool = &app_state.foreman_db.pool;
            let name = api::auth::server_name(pool, &app_state.info.hostname)
                .await
                .unwrap_or_else(|_| "Foreman".to_owned());
            let needs_setup = !foreman_core::auth::has_admin(pool).await.unwrap_or(true);
            net::announce(
                &app_state.info.server_id,
                &name,
                app_state.info.version,
                needs_setup,
                &app_state.info.hostname,
                cfg.port,
                &ips,
            )
        };

        let servers = listeners.into_iter().map(|(_, l)| {
            Box::pin(
                axum::serve(
                    l,
                    app.clone()
                        .into_make_service_with_connect_info::<SocketAddr>(),
                )
                .into_future(),
            )
        });
        tokio::select! {
            (res, _, _) = futures_util::future::select_all(servers) => {
                res.map_err(|e| anyhow::anyhow!("server error: {e}"))?;
                break;
            }
            _ = &mut shutdown => break,
            _ = stop.cancelled() => break,
            changed = bind_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
        }
    }

    // Listeners are closed; stop Spoolman's too, then close the databases so SQLite
    // checkpoints its WAL before the process goes away.
    stop.cancel();
    app_state.foreman_db.pool.close().await;
    let _ = tracking.serve_api(false).await;
    if let Some(sm) = spoolman.get() {
        sm.db.pool.close().await;
    }
    info!("foreman-server stopped");
    Ok(())
}

/// Listeners for `host`, dual-stack so a client works whichever family it resolves
/// first: wildcard (`0.0.0.0`/`::`) → `0.0.0.0` plus `[::]` (v6-only, best effort);
/// loopback → `127.0.0.1` plus `::1` (best effort); anything else as given.
async fn bind_listeners(
    host: &str,
    port: u16,
) -> anyhow::Result<Vec<(SocketAddr, tokio::net::TcpListener)>> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let ip: IpAddr = if host == "localhost" {
        Ipv4Addr::LOCALHOST.into()
    } else {
        host.parse().unwrap_or(Ipv4Addr::LOCALHOST.into())
    };
    let v6 = |ip: Ipv6Addr| SocketAddr::from((ip, port));
    let v4 = |ip: Ipv4Addr| SocketAddr::from((ip, port));
    let mut out = Vec::new();
    if ip.is_unspecified() {
        // Two sockets, `0.0.0.0` and `[::]` (v6-only), like loopback: clearer in
        // `ss` and works where dual-stack sockets are disabled.
        out.push((
            v4(Ipv4Addr::UNSPECIFIED),
            bind_with_retry(v4(Ipv4Addr::UNSPECIFIED), true).await?,
        ));
        match bind_with_retry(v6(Ipv6Addr::UNSPECIFIED), true).await {
            Ok(l) => out.push((v6(Ipv6Addr::UNSPECIFIED), l)),
            Err(e) => warn!("[::] bind failed ({e}); IPv4 only"),
        }
    } else if ip.is_loopback() {
        out.push((
            v4(Ipv4Addr::LOCALHOST),
            bind_with_retry(v4(Ipv4Addr::LOCALHOST), true).await?,
        ));
        match bind_with_retry(v6(Ipv6Addr::LOCALHOST), true).await {
            Ok(l) => out.push((v6(Ipv6Addr::LOCALHOST), l)),
            Err(e) => warn!("[::1] bind failed ({e}); IPv4 loopback only"),
        }
    } else {
        let a = SocketAddr::new(ip, port);
        out.push((a, bind_with_retry(a, true).await?));
    }
    Ok(out)
}

fn bind_socket(addr: SocketAddr, v6_only: bool) -> std::io::Result<tokio::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    if addr.is_ipv6() {
        socket.set_only_v6(v6_only)?;
    }
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    tokio::net::TcpListener::from_std(socket.into())
}

/// Bind, retrying briefly while the port is in use (the previous listener may still be closing).
async fn bind_with_retry(
    addr: SocketAddr,
    v6_only: bool,
) -> anyhow::Result<tokio::net::TcpListener> {
    let mut last = None;
    for _ in 0..10 {
        match bind_socket(addr, v6_only) {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Err(e) => {
                last = Some(e);
                break;
            }
        }
    }
    Err(anyhow::anyhow!(
        "failed to bind {addr}: {}",
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

/// Persistent server id (UUID v4, created once).
async fn server_id(db: &ForemanDb) -> anyhow::Result<String> {
    if let Some(id) = repo::setting::get(&db.pool, "server.id").await? {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().to_string();
    repo::setting::set(&db.pool, "server.id", &id).await?;
    Ok(id)
}

/// `foreman-server reset-admin`: set a new admin password from the terminal.
pub async fn reset_admin_cli(cfg: config::ServerConfig) -> anyhow::Result<()> {
    use std::io::Write as _;

    let db = ForemanDb::connect(&cfg.data_dir.join("foreman.db")).await?;
    let current = foreman_core::auth::admin_username(&db.pool).await?;
    let default_user = current.clone().unwrap_or_else(|| "admin".to_owned());
    print!("Username [{default_user}]: ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let username = match line.trim() {
        "" => default_user,
        u => u.to_owned(),
    };
    let pw = rpassword::prompt_password(format!(
        "New password (min {} characters): ",
        foreman_core::auth::MIN_PASSWORD_LEN
    ))?;
    foreman_core::auth::check_password_rules(&pw)?;
    let pw2 = rpassword::prompt_password("Repeat password: ")?;
    if pw != pw2 {
        anyhow::bail!("passwords do not match");
    }
    foreman_core::auth::reset_admin(&db.pool, &username, &pw).await?;
    println!("Admin '{username}' saved. All sessions were signed out.");
    Ok(())
}

/// Lifetime of a `dev-token` session.
const DEV_TOKEN_TTL_SECS: i64 = 30 * 60;

/// `foreman-server dev-token`: mint a short-lived admin session for local testing and
/// print only the bearer token to stdout. Use this instead of editing the database.
pub async fn dev_token_cli(cfg: config::ServerConfig) -> anyhow::Result<()> {
    let db = ForemanDb::connect(&cfg.data_dir.join("foreman.db")).await?;
    if foreman_core::auth::admin_username(&db.pool)
        .await?
        .is_none()
    {
        anyhow::bail!(
            "no admin account yet: finish setup first (an unclaimed server only answers health/info/setup)"
        );
    }
    let (token, expires_at) =
        foreman_core::auth::create_session(&db.pool, DEV_TOKEN_TTL_SECS, None, Some("dev-token"))
            .await?;
    eprintln!(
        "dev-token: admin session valid for {} min (expires at unix {expires_at}); send as `Authorization: Bearer <token>`",
        DEV_TOKEN_TTL_SECS / 60
    );
    println!("{token}");
    Ok(())
}

/// The built-in Spoolman's SQLite file, when it is on and uses SQLite.
fn spoolman_sqlite_path(cfg: &config::ServerConfig) -> Option<PathBuf> {
    if !cfg.spoolman_enabled {
        return None;
    }
    let sm = SpoolmanConfig::from_env().ok()?;
    (sm.db_type == spoolman_rs::config::DbType::Sqlite).then(|| sm.sqlite_path())
}

/// `foreman-server backup [FOLDER]`: write a backup now (safe while the server runs).
/// Uses the saved folder / Library / encryption settings unless a folder is given.
pub async fn backup_cli(cfg: config::ServerConfig, dir: Option<PathBuf>) -> anyhow::Result<()> {
    let db = ForemanDb::connect(&cfg.data_dir.join("foreman.db")).await?;
    let settings: backup::BackupSettings = repo::setting::get(&db.pool, backup::SETTING_KEY)
        .await?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    db.pool.close().await;
    let passphrase = if settings.encrypt {
        Some(rpassword::prompt_password("Backup passphrase: ")?)
    } else {
        None
    };
    let entry = backup::create(
        &backup::Sources {
            data_dir: cfg.data_dir.clone(),
            spoolman_db: spoolman_sqlite_path(&cfg),
        },
        &backup::BackupOptions {
            dest_dir: dir.unwrap_or_else(|| PathBuf::from(&settings.dir)),
            include_library: settings.include_library,
            passphrase,
            kind: backup::BackupKind::Manual,
        },
    )
    .await?;
    println!("{}", entry.path);
    Ok(())
}

/// `foreman-server restore FILE`: restore a backup while the server is stopped (for
/// when the app itself is broken). Saves the current state first, like the app does.
pub async fn restore_cli(cfg: config::ServerConfig, file: PathBuf) -> anyhow::Result<()> {
    let probe = SocketAddr::from(([127, 0, 0, 1], cfg.port));
    if tokio::net::TcpStream::connect(probe).await.is_ok() {
        anyhow::bail!(
            "something is listening on port {}: stop Foreman first (or restore from Settings → Backup)",
            cfg.port
        );
    }
    let passphrase = if file.to_string_lossy().ends_with(".age") {
        Some(rpassword::prompt_password("Backup passphrase: ")?)
    } else {
        None
    };
    std::fs::create_dir_all(&cfg.data_dir)?;
    let m = backup::stage(&cfg.data_dir, &file, passphrase.as_deref()).await?;
    println!(
        "Backup from {} (Foreman {}, {} printers, {} spools, {} filaments) checked.",
        m.created_at, m.foreman_version, m.counts.printers, m.counts.spools, m.counts.filaments
    );
    let src = backup::Sources {
        data_dir: cfg.data_dir.clone(),
        spoolman_db: spoolman_sqlite_path(&cfg),
    };
    match backup::apply_pending(&src).await? {
        Some(a) => {
            if let Some(s) = a.snapshot {
                println!("Previous state saved as {}", s.display());
            }
            println!("Restored into {}. Start Foreman.", cfg.data_dir.display());
            Ok(())
        }
        None => anyhow::bail!("nothing was staged"),
    }
}

/// Connect the built-in Spoolman database (its API is started separately, see
/// [`tracking::Tracking::serve_api`]).
async fn spawn_spoolman(cfg: &config::ServerConfig, shared: &std::sync::OnceLock<SpoolmanState>) {
    if !cfg.spoolman_enabled {
        return;
    }
    match SpoolmanConfig::from_env() {
        Ok(spoolman_cfg) => match SpoolmanDb::connect(&spoolman_cfg).await {
            Ok(db) => {
                if let Err(e) = extra_field::ensure_foreman_defaults(&db.pool, &db.engine).await {
                    warn!("could not create Foreman default extra fields: {e}");
                }
                // The job engine deducts filament through the same DB + events.
                let state = SpoolmanState::new(db, spoolman_cfg);
                state.catalogue.start_sync();
                let _ = shared.set(state);
            }
            Err(e) => warn!("spoolman-rs database connect failed: {e}"),
        },
        Err(e) => warn!("spoolman-rs config error (spoolman-rs disabled): {e}"),
    }
}

/// Max body for Library / slicer uploads (G-code and 3MF can be large).
const UPLOAD_LIMIT: usize = 2 * 1024 * 1024 * 1024;

/// Build the HTTP router (all routes behind [`auth::require_auth`]).
fn build_router(app_state: AppState, frontend_dist: PathBuf) -> Router {
    // Static file serving for the frontend.

    let spa_fallback = frontend_dist.join("index.html");

    let static_service = if frontend_dist.exists() {
        get_service(ServeDir::new(&frontend_dist).fallback(ServeFile::new(&spa_fallback)))
    } else {
        get_service(ServeDir::new(&frontend_dist))
    };

    // MCP tools call the same routes in-process, as the calling key (no auth layer).
    // The same route-table check and audit rows as require_auth, for the key's person.
    let mcp_svc = mcp::McpService::new(
        api_routes()
            .layer(middleware::from_fn_with_state(
                app_state.clone(),
                auth::check_in_process,
            ))
            .with_state(app_state.clone()),
    );

    api_routes()
        .route(
            mcp::PATH,
            post(mcp::handle)
                .get(mcp::method_not_allowed)
                .delete(mcp::method_not_allowed),
        )
        // Foreman Connect: Prusa printers talk to Foreman as their Connect server.
        // Not under /api (no Foreman login: the printer sends its Connect token),
        // and not in the MCP routes.
        .route(
            "/p/register",
            post(api::prusa_connect::register).get(api::prusa_connect::register_poll),
        )
        .route("/p/telemetry", post(api::prusa_connect::http_message))
        .route("/p/events", post(api::prusa_connect::http_message))
        .route("/p/ws", get(api::prusa_connect::ws))
        .layer(Extension(mcp_svc))
        .fallback_service(static_service)
        .layer(middleware::from_fn_with_state(
            app_state.clone(),
            auth::require_auth,
        ))
        .with_state(app_state)
        .layer(
            // URIs may carry scoped `?token=`s; never log them.
            TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<_>| {
                tracing::debug_span!(
                    "request",
                    method = %req.method(),
                    uri = %auth::redact_token(&req.uri().to_string()),
                )
            }),
        )
        .layer(CorsLayer::permissive())
}

/// Every `/api`, `/ws` and `/theme` route (no auth layer, no static files).
fn api_routes() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(api::health::health))
        // Auth
        .route("/api/info", get(api::auth::info))
        .route("/api/auth/setup", post(api::auth::setup))
        .route("/api/auth/login", post(api::auth::login))
        .route("/api/auth/logout", post(api::auth::logout))
        .route(
            "/api/auth/me",
            get(api::auth::me).patch(api::users::update_me),
        )
        .route("/api/auth/password", post(api::users::change_password))
        .route(
            "/api/auth/sign-out-everywhere",
            post(api::users::sign_out_everywhere),
        )
        .route("/api/auth/roles", get(api::users::roles))
        .route("/api/auth/link", post(api::users::link_info))
        .route("/api/auth/link/redeem", post(api::users::redeem))
        .route("/api/auth/url-token", post(api::auth::url_token))
        // People (doc 22)
        .route("/api/users", get(api::users::list).post(api::users::create))
        .route(
            "/api/users/{id}",
            patch(api::users::update).delete(api::users::delete),
        )
        .route("/api/users/{id}/reset", post(api::users::reset))
        .route("/api/users/{id}/sign-out", post(api::users::sign_out))
        .route("/api/users/invites", post(api::users::invite))
        .route("/api/users/invites/{id}", delete(api::users::cancel_invite))
        .route(
            "/api/users/invites/{id}/renew",
            post(api::users::renew_invite),
        )
        .route("/api/audit", get(api::users::audit_list))
        .route(
            "/api/auth/api-keys",
            get(api::auth::list_keys).post(api::auth::create_key),
        )
        .route("/api/auth/api-keys/{id}", delete(api::auth::revoke_key))
        .route(
            "/api/settings/network",
            get(api::auth::get_network).put(api::auth::put_network),
        )
        .route(
            "/api/settings/server",
            get(api::auth::get_server).put(api::auth::put_server),
        )
        // First-run setup (6.4)
        .route("/api/setup", get(api::setup::get))
        .route("/api/setup/step", post(api::setup::step))
        .route("/api/setup/skip", post(api::setup::skip))
        .route("/api/setup/restart", post(api::setup::restart))
        .route("/api/setup/finish", post(api::setup::finish))
        .route("/api/setup/data/fresh", post(api::setup::data_fresh))
        .route("/api/setup/data/detect-path", post(api::setup::detect_path))
        .route(
            "/api/setup/data/detect-upload",
            post(api::setup::detect_upload).layer(DefaultBodyLimit::max(api::setup::UPLOAD_LIMIT)),
        )
        .route("/api/setup/data/detect-url", post(api::setup::detect_url))
        .route("/api/setup/data/import", post(api::setup::import))
        .route("/api/setup/data/discard", post(api::setup::discard))
        .route("/api/setup/discover", post(api::setup::discover))
        .route("/api/setup/probe", post(api::setup::probe))
        .route("/api/setup/printers", post(api::setup::add_printer))
        .route("/api/setup/marlin-presets", get(api::setup::marlin_presets))
        .route("/api/setup/slicer-key", post(api::setup::slicer_key))
        .route("/api/setup/backup", post(api::setup::backup))
        .route("/api/printers", get(api::printers::list_printers))
        // Command palette (docs/02, docs/03)
        .route("/api/search", get(api::search::search))
        .route("/api/remote-access", get(api::remote_access::get))
        .route("/api/remote-access/check", post(api::remote_access::check))
        // Saved skins (theme files + their custom CSS)
        .route(
            "/api/themes",
            get(api::themes::list)
                .post(api::themes::create)
                .layer(DefaultBodyLimit::max(api::themes::BODY_LIMIT)),
        )
        .route(
            "/api/themes/{id}",
            put(api::themes::replace)
                .delete(api::themes::remove)
                .layer(DefaultBodyLimit::max(api::themes::BODY_LIMIT)),
        )
        // Phone notifications (Web Push)
        .route("/api/push", get(api::push::overview))
        .route("/api/push/subscriptions", post(api::push::subscribe))
        .route(
            "/api/push/subscriptions/{id}",
            patch(api::push::set_events).delete(api::push::remove),
        )
        .route("/api/push/subscriptions/{id}/test", post(api::push::test))
        // Notification rules per printer (Notification Centre)
        .route("/api/notifications", get(api::notify::overview))
        .route(
            "/api/printers/{id}/notifications",
            get(api::notify::get).put(api::notify::set),
        )
        // Library
        .route("/api/library", get(api::library::list))
        .route("/api/library/trash", get(api::library::list_trash))
        .route("/api/library/files/{id}", get(api::library::details))
        .route("/api/library/files/{id}/thumb", get(api::library::thumb))
        .route("/api/library/files/{id}/model", get(api::library::model))
        .route("/api/library/files/{id}/gcode", get(api::library::gcode))
        .route(
            "/api/library/files/{id}/toolpath",
            get(api::toolpath::library).layer(toolpath_gzip()),
        )
        .route(
            "/api/library/files/{id}/download",
            get(api::library::download),
        )
        .route(
            "/api/library/upload",
            post(api::library::upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/api/library/folders", post(api::library::new_folder))
        .route(
            "/api/library/entries/{id}",
            patch(api::library::patch_entry).delete(api::library::trash_entry),
        )
        .route(
            "/api/library/entries/{id}/restore",
            post(api::library::restore_entry),
        )
        .route("/api/library/trash-many", post(api::library::trash_many))
        .route(
            "/api/library/restore-many",
            post(api::library::restore_many),
        )
        // Send (3.4): print-now + compat check
        .route(
            "/api/spools",
            get(api::spools::list).post(api::filaments::create_spools),
        )
        .route("/api/spools/loaded", get(api::spools::loaded))
        .route("/api/spools/locations", get(api::filaments::locations))
        .route("/api/spools/{id}", patch(api::spools::edit))
        .route("/api/spools/{id}/reweigh", post(api::usage::reweigh))
        .route("/api/spools/{id}/usage", get(api::usage::spool_usage))
        .route("/api/jobs/{id}/attribute", post(api::usage::attribute))
        .route(
            "/api/settings/usage",
            get(api::usage::get_settings).put(api::usage::put_settings),
        )
        .route("/api/spools/{id}/clone", post(api::filaments::clone_spool))
        // Filaments + vendors (4.2)
        .route("/api/filament/catalogue", get(api::filaments::catalogue))
        .route("/api/filament/external", get(api::filaments::external))
        .route(
            "/api/settings/catalogue",
            get(api::filaments::catalogue_sources).put(api::filaments::set_catalogue_sources),
        )
        .route(
            "/api/vendors",
            get(api::filaments::list_vendors).post(api::filaments::create_vendor),
        )
        .route("/api/vendors/{id}", patch(api::filaments::update_vendor))
        .route(
            "/api/filaments",
            get(api::filaments::list_filaments).post(api::filaments::create_filament),
        )
        .route(
            "/api/filaments/{id}",
            get(api::filaments::get_filament).patch(api::filaments::update_filament),
        )
        .route(
            "/api/filaments/{id}/swatch",
            put(api::filaments::set_swatch),
        )
        // Templates + projects (5.1)
        .route(
            "/api/templates",
            get(api::projects::list_templates).post(api::projects::create_template),
        )
        .route(
            "/api/templates/{id}",
            get(api::projects::get_template)
                .put(api::projects::update_template)
                .delete(api::projects::delete_template),
        )
        .route("/api/templates/{id}/plan", get(api::projects::plan))
        .route(
            "/api/projects",
            get(api::projects::list).post(api::projects::create),
        )
        .route(
            "/api/projects/from-files",
            post(api::projects::create_from_files),
        )
        .route(
            "/api/projects/spool-options",
            post(api::projects::spool_options),
        )
        .route(
            "/api/projects/{id}",
            get(api::projects::get).patch(api::projects::update),
        )
        .route(
            "/api/projects/{id}/print-remaining",
            post(api::projects::print_remaining),
        )
        .route(
            "/api/projects/{id}/slots/{key}",
            put(api::projects::set_slot),
        )
        .route("/api/project-plates/{id}", patch(api::projects::set_copies))
        .route(
            "/api/project-plates/{id}/done",
            post(api::projects::mark_done),
        )
        // Inventory + locations (4.3)
        .route("/api/inventory", get(api::inventory::get))
        .route(
            "/api/inventory/{filament_id}",
            put(api::inventory::track).delete(api::inventory::untrack),
        )
        .route(
            "/api/spool-locations",
            get(api::inventory::locations).post(api::inventory::add_location),
        )
        .route(
            "/api/spool-locations/{name}",
            patch(api::inventory::rename_location).delete(api::inventory::delete_location),
        )
        .route("/api/printers/{id}/spools", get(api::spools::printer_slots))
        .route(
            "/api/printers/{id}/spools/candidates",
            get(api::spools::candidates),
        )
        .route("/api/printers/{id}/ams/{slot}", get(api::ams::question))
        .route(
            "/api/printers/{id}/ams/{slot}/assign",
            post(api::ams::assign),
        )
        .route("/api/printers/{id}/spools/check", post(api::spools::check))
        .route("/api/printers/{id}/spools/load", post(api::spools::load))
        .route(
            "/api/printers/{id}/spools/unload",
            post(api::spools::unload),
        )
        .route("/api/printers/{id}/spools/undo", post(api::spools::undo))
        .route("/api/send/check/{file_id}", get(api::send::check_file))
        .route("/api/send/files", get(api::send::files))
        .route("/api/send", post(api::send::send_file))
        // Queues (3.5)
        .route("/api/queue", get(api::queue::board).post(api::queue::add))
        .route("/api/queue/{id}", delete(api::queue::remove))
        .route("/api/queue/{id}/move", post(api::queue::move_item))
        .route(
            "/api/printers/{id}/queue/start-next",
            post(api::queue::start_next),
        )
        .route(
            "/api/printers/{id}/plate-cleared",
            post(api::queue::plate_cleared),
        )
        // Jobs (3.6): history + stats
        // Calibration (5.4, W10): skew per printer, shrinkage per filament
        .route(
            "/api/calibration/skew",
            get(api::calibration::skew_printers),
        )
        .route(
            "/api/calibration/skew/preview",
            post(api::calibration::skew_preview),
        )
        .route(
            "/api/calibration/skew/{id}/measurements",
            post(api::calibration::skew_measure),
        )
        .route(
            "/api/calibration/skew/{id}/apply",
            post(api::calibration::skew_apply),
        )
        .route(
            "/api/calibration/skew/{id}/clear",
            post(api::calibration::skew_clear),
        )
        .route(
            "/api/calibration/skew/{id}/macros",
            get(api::calibration::macros_preview).post(api::calibration::macros_apply),
        )
        .route("/api/calibration/models", get(api::calibration::models))
        .route(
            "/api/calibration/models/{id}/sliced",
            get(api::calibration::model_sliced),
        )
        .route(
            "/api/calibration/models/{id}/slice-settings",
            get(api::calibration::model_slice_settings),
        )
        .route(
            "/api/calibration/flow/{id}",
            post(api::calibration::flow_save),
        )
        .route(
            "/api/calibration/models/{id}/library",
            post(api::calibration::model_to_library),
        )
        .route(
            "/api/calibration/shrinkage",
            get(api::calibration::shrink_filaments),
        )
        .route(
            "/api/calibration/shrinkage/preview",
            post(api::calibration::shrink_preview),
        )
        .route(
            "/api/calibration/shrinkage/{id}",
            post(api::calibration::shrink_save),
        )
        // Shake&Tune history (doc 15)
        .route("/api/shaketune/overview", get(api::shaketune::overview))
        .route("/api/shaketune/settings", put(api::shaketune::settings))
        .route("/api/shaketune/runs", get(api::shaketune::runs))
        .route("/api/shaketune/compare", get(api::shaketune::compare))
        .route("/api/shaketune/trends", get(api::shaketune::trends))
        .route(
            "/api/shaketune/runs/{id}",
            get(api::shaketune::run).patch(api::shaketune::update),
        )
        .route("/api/shaketune/runs/{id}/png", get(api::shaketune::png))
        .route("/api/shaketune/runs/{id}/raw", get(api::shaketune::raw))
        .route(
            "/api/shaketune/runs/{id}/recompute",
            post(api::shaketune::recompute),
        )
        .route(
            "/api/printers/{id}/shaketune/scan",
            post(api::shaketune::scan),
        )
        // Exports + swatches (5.5, W11)
        .route("/api/exports", get(api::exports::list))
        .route("/api/exports/orca", post(api::exports::orca))
        .route("/api/exports/hueforge", post(api::exports::hueforge))
        .route("/api/exports/spools.csv", get(api::exports::spools_csv))
        .route(
            "/api/exports/spoolman.json",
            get(api::exports::spoolman_json),
        )
        // Bambu Cloud accounts + sign-in (doc 07 §B)
        .route(
            "/api/bambu/accounts",
            get(api::bambu_accounts::list).post(api::bambu_accounts::create),
        )
        .route(
            "/api/bambu/accounts/{id}",
            delete(api::bambu_accounts::remove),
        )
        .route(
            "/api/bambu/accounts/{id}/signin",
            post(api::bambu_accounts::signin),
        )
        .route(
            "/api/bambu/accounts/{id}/code",
            post(api::bambu_accounts::code),
        )
        .route(
            "/api/bambu/accounts/{id}/devices/{serial}/link",
            post(api::bambu_accounts::link).delete(api::bambu_accounts::unlink),
        )
        .route(
            "/api/printers/{id}/cloud-history",
            get(api::bambu_accounts::printer_history),
        )
        .route(
            "/api/bambu/accounts/{id}/token",
            post(api::bambu_accounts::paste_token),
        )
        .route(
            "/api/bambu/accounts/{id}/devices",
            get(api::bambu_accounts::devices),
        )
        .route(
            "/api/bambu/accounts/{id}/makerworld",
            put(api::bambu_accounts::set_makerworld),
        )
        // Models tab: MakerWorld + Printables (doc 24)
        .route("/api/models-web/sites", get(api::models_web::sites))
        .route("/api/models-web/health", get(api::models_web::health))
        .route("/api/models-web/home/{site}", get(api::models_web::home))
        .route(
            "/api/models-web/feed/{site}/{key}",
            get(api::models_web::feed),
        )
        .route(
            "/api/models-web/categories/{site}",
            get(api::models_web::categories),
        )
        .route(
            "/api/models-web/search/{site}",
            get(api::models_web::search),
        )
        .route(
            "/api/models-web/model/{site}/{id}",
            get(api::models_web::model),
        )
        .route(
            "/api/models-web/reviews/{site}/{id}",
            get(api::models_web::reviews),
        )
        .route(
            "/api/models-web/resolve-url",
            post(api::models_web::resolve_url),
        )
        .route("/api/models-web/img", get(api::models_web::img))
        .route(
            "/api/models-web/import",
            post(api::models_web::start_import),
        )
        .route(
            "/api/models-web/printables/hand-import",
            post(api::models_web::printables_hand_import)
                .layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route(
            "/api/models-web/makerworld/usage",
            get(api::models_web::makerworld_usage),
        )
        .route(
            "/api/models-web/makerworld/mine/collections",
            get(api::models_web::my_collections),
        )
        .route(
            "/api/models-web/makerworld/mine/collections/{id}",
            get(api::models_web::my_collection),
        )
        .route(
            "/api/models-web/makerworld/mine/{list}",
            get(api::models_web::my_list),
        )
        .route(
            "/api/settings/models-web",
            get(api::models_web::get_settings).put(api::models_web::put_settings),
        )
        // A person's own Printables sign-in (doc 24 W6b); the token is never sent back.
        .route(
            "/api/me/printables",
            get(api::models_web::printables_status)
                .put(api::models_web::printables_sign_in)
                .delete(api::models_web::printables_sign_out),
        )
        // A person's own Bambu account (My account): the same handlers check the owner.
        .route(
            "/api/me/bambu/accounts",
            get(api::bambu_accounts::list_mine).post(api::bambu_accounts::create_mine),
        )
        .route(
            "/api/me/bambu/accounts/{id}",
            delete(api::bambu_accounts::remove),
        )
        .route(
            "/api/me/bambu/accounts/{id}/signin",
            post(api::bambu_accounts::signin),
        )
        .route(
            "/api/me/bambu/accounts/{id}/code",
            post(api::bambu_accounts::code),
        )
        .route(
            "/api/me/bambu/accounts/{id}/token",
            post(api::bambu_accounts::paste_token),
        )
        .route(
            "/api/me/bambu/accounts/{id}/makerworld",
            put(api::bambu_accounts::set_makerworld),
        )
        .route(
            "/api/library/files/{id}/source",
            get(api::models_web::library_source),
        )
        // Backup + restore (6.2, W14)
        .route("/api/backup", get(api::backup::overview))
        .route("/api/backup/settings", put(api::backup::put_settings))
        .route("/api/backup/check-dir", post(api::backup::check_dir))
        .route("/api/backup/run", post(api::backup::run_now))
        .route("/api/backup/inspect", post(api::backup::inspect))
        .route("/api/backup/restore", post(api::backup::restore))
        .route("/api/swatch/fit", post(api::exports::swatch_fit))
        .route("/api/swatch/stl", post(api::exports::swatch_stl))
        .route("/api/swatch/batch", post(api::exports::swatch_batch))
        .route(
            "/api/settings/filament",
            get(api::tracking::get_settings).put(api::tracking::put_settings),
        )
        .route(
            "/api/settings/filament/preview",
            get(api::tracking::get_preview),
        )
        .route("/api/maintenance", get(api::maintenance::overview))
        .route(
            "/api/maintenance/settings",
            put(api::maintenance::put_settings),
        )
        .route(
            "/api/maintenance/templates",
            get(api::maintenance::templates),
        )
        .route(
            "/api/maintenance/from-templates",
            post(api::maintenance::from_templates),
        )
        .route(
            "/api/maintenance/tasks",
            post(api::maintenance::create_task),
        )
        .route(
            "/api/maintenance/tasks/{id}",
            put(api::maintenance::update_task).delete(api::maintenance::delete_task),
        )
        .route(
            "/api/maintenance/tasks/{id}/done",
            post(api::maintenance::mark_done),
        )
        .route(
            "/api/maintenance/tasks/{id}/snooze",
            post(api::maintenance::snooze),
        )
        .route("/api/maintenance/history", get(api::maintenance::history))
        .route(
            "/api/maintenance/history/{id}",
            delete(api::maintenance::undo_done),
        )
        .route("/api/jobs", get(api::jobs::list))
        .route("/api/jobs/stats", get(api::jobs::stats))
        .route(
            "/api/jobs/{id}",
            get(api::jobs::get)
                .patch(api::jobs::rate)
                .delete(api::jobs::delete),
        )
        .route("/api/jobs/{id}/duration", put(api::jobs::set_duration))
        // Locations (printer G-code storage) + transfers
        .route("/api/locations", get(api::storage::locations))
        .route("/api/printers/{id}/storage", get(api::storage::list))
        .route("/api/printers/{id}/storage/thumb", get(api::storage::thumb))
        .route(
            "/api/printers/{id}/storage/download",
            get(api::storage::download),
        )
        .route(
            "/api/printers/{id}/storage/toolpath",
            get(api::toolpath::printer).layer(toolpath_gzip()),
        )
        .route(
            "/api/printers/{id}/storage/folders",
            post(api::storage::new_folder),
        )
        .route(
            "/api/printers/{id}/storage/rename",
            post(api::storage::rename),
        )
        .route(
            "/api/printers/{id}/storage/delete",
            post(api::storage::delete),
        )
        .route(
            "/api/printers/{id}/storage/upload",
            post(api::storage::upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route(
            "/api/transfers",
            get(api::storage::list_transfers).post(api::storage::start_transfer),
        )
        .route("/api/transfers/clear", post(api::storage::clear_transfers))
        .route(
            "/api/transfers/{id}/cancel",
            post(api::storage::cancel_transfer),
        )
        .route(
            "/api/settings/library",
            get(api::library::get_settings).put(api::library::put_settings),
        )
        // OctoPrint-compatible upload for slicers (X-Api-Key)
        .route("/api/version", get(api::library::octoprint_version))
        .route("/api/server", get(api::library::octoprint_server))
        .route(
            "/api/files/local",
            post(api::library::octoprint_upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        // The same under `/slicer/{id}`: the older per-printer URL, still served.
        .route(
            "/slicer/{id}/api/version",
            get(api::library::octoprint_version),
        )
        .route(
            "/slicer/{id}/api/server",
            get(api::library::octoprint_server),
        )
        .route(
            "/slicer/{id}/api/files/local",
            post(api::library::octoprint_printer_upload).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/api/slicing/status", get(api::slicing::status))
        .route("/api/slicing/rescan", post(api::slicing::rescan))
        .route("/api/slicing/config", put(api::slicing::put_config))
        .route("/api/slicing/presets", get(api::slicing::presets_list))
        .route(
            "/api/slicing/presets/import",
            post(api::slicing::presets_import),
        )
        .route(
            "/api/slicing/presets/upload",
            post(api::slicing::presets_upload)
                .layer(DefaultBodyLimit::max(api::slicing::UPLOAD_LIMIT)),
        )
        .route("/api/slicing/printers", get(api::slicing::list_printers))
        .route(
            "/api/slicing/printers/{id}",
            get(api::slicing::get_printer)
                .put(api::slicing::put_printer)
                .delete(api::slicing::delete_printer),
        )
        .route(
            "/api/slicing/printers/{id}/processes",
            get(api::slicing::printer_processes),
        )
        .route(
            "/api/slicing/printers/{id}/gcode",
            get(api::slicing::get_printer_gcode).put(api::slicing::put_printer_gcode),
        )
        .route("/api/slicing/inspect", post(api::slicing::inspect))
        .route("/api/slicing/settings", post(api::slicing::settings_values))
        .route("/api/slicing/schema", get(api::slicing::schema))
        .route(
            "/api/slicing/jobs",
            get(api::slicing::jobs).post(api::slicing::start),
        )
        .route(
            "/api/slicing/jobs/{id}",
            get(api::slicing::job).delete(api::slicing::discard),
        )
        .route("/api/slicing/jobs/{id}/cancel", post(api::slicing::cancel))
        .route("/api/slicing/jobs/{id}/save", post(api::slicing::save))
        .route(
            "/api/slicing/jobs/{id}/queue-plates",
            post(api::slicing::queue_plates),
        )
        .route("/api/slicing/jobs/{id}/gcode", get(api::slicing::gcode))
        .route(
            "/api/slicing/jobs/{id}/toolpath",
            get(api::toolpath::slicing_job).layer(toolpath_gzip()),
        )
        .route("/api/slicing/jobs/{id}/file", get(api::slicing::file))
        .route("/api/slicing/swatch", post(api::slicing::swatch))
        .route("/api/slicers", get(api::slicers::overview))
        .route("/api/slicers/{id}/key", post(api::slicers::make_key))
        .route("/api/printers", post(api::printers::create_printer))
        .route(
            "/api/printers/camera-test",
            post(api::printers::camera_test),
        )
        .route("/api/printers/{id}", delete(api::printers::delete_printer))
        .route(
            "/api/printers/{id}",
            put(api::printer_paths::update_printer),
        )
        .route("/api/printers/{id}/snapshot", get(api::printers::snapshot))
        .route("/api/printers/{id}/stream", get(bambu_camera::stream))
        .route("/api/printers/{id}/video", get(bambu_video::video))
        .route(
            "/api/printers/{id}/trust-new-cert",
            post(api::printers::trust_new_cert),
        )
        // Printer paths
        .route(
            "/api/printers/{id}/paths",
            get(api::printer_paths::list_paths).post(api::printer_paths::create_path),
        )
        .route(
            "/api/printers/{id}/paths/{pid}",
            put(api::printer_paths::update_path).delete(api::printer_paths::delete_path),
        )
        .route(
            "/api/printers/{id}/paths/reorder",
            post(api::printer_paths::reorder_paths),
        )
        .route(
            "/api/printers/{id}/paths/test-all",
            post(api::printer_paths::test_all_paths),
        )
        .route(
            "/api/printers/{id}/active-path",
            get(api::printer_paths::get_active_path),
        )
        .route(
            "/api/printers/{id}/paths/switch-back",
            post(api::printer_paths::switch_back),
        )
        // Foreman Connect pairing (Prusa printers)
        .route(
            "/api/printers/{id}/connect",
            get(api::prusa_connect::link_state)
                .post(api::prusa_connect::pair)
                .delete(api::prusa_connect::unlink),
        )
        .route(
            "/api/connect/registrations",
            get(api::prusa_connect::registrations),
        )
        // Printer commands + status + capabilities
        .route(
            "/api/printers/{id}/commands/{kind}",
            post(api::printer_commands::send_command),
        )
        .route(
            "/api/printers/{id}/confirm-cancel",
            post(api::printer_commands::confirm_cancel),
        )
        .route(
            "/api/printers/{id}/capabilities",
            get(api::printer_commands::get_capabilities),
        )
        .route(
            "/api/printers/{id}/status",
            get(api::printer_commands::get_status),
        )
        // Temp presets
        .route(
            "/api/printers/{id}/presets",
            get(api::printer_commands::list_presets).post(api::printer_commands::create_preset),
        )
        .route(
            "/api/printers/{id}/presets/{pid}",
            delete(api::printer_commands::delete_preset),
        )
        // Macro favourites
        .route(
            "/api/printers/{id}/macro-favourites",
            get(api::printer_commands::list_favourites).post(api::printer_commands::add_favourite),
        )
        .route(
            "/api/printers/{id}/macro-favourites/{fid}",
            delete(api::printer_commands::remove_favourite),
        )
        .route("/api/attention", get(api::attention::list_attention))
        .route("/api/attention/count", get(api::attention::attention_count))
        .route(
            "/api/attention/{id}/dismiss",
            post(api::attention::dismiss_attention),
        )
        // SSH / SFTP / shell-macros
        .route("/api/ssh/public-key", get(api::ssh::get_public_key))
        .route(
            "/api/printers/{id}/ssh",
            get(api::ssh::get_ssh)
                .put(api::ssh::upsert_ssh)
                .delete(api::ssh::delete_ssh),
        )
        .route(
            "/api/printers/{id}/ssh/trust",
            post(api::ssh::trust_host_key),
        )
        .route("/api/printers/{id}/ssh/test", post(api::ssh::test_ssh))
        .route("/api/printers/{id}/ssh/host", get(api::ssh::get_host))
        .route(
            "/api/printers/{id}/ssh/install-key",
            post(api::ssh::install_key),
        )
        .route(
            "/api/printers/{id}/ssh/session",
            get(api::ssh::session_status).delete(api::ssh::close_session),
        )
        .route("/api/printers/{id}/files/roots", get(api::ssh::roots))
        .route(
            "/api/printers/{id}/files",
            get(api::ssh::list_files).delete(api::ssh::delete_file),
        )
        .route("/api/printers/{id}/files/read", get(api::ssh::read_file))
        .route(
            "/api/printers/{id}/files/download",
            get(api::ssh::download_file),
        )
        .route("/api/printers/{id}/files/write", put(api::ssh::write_file))
        .route(
            "/api/printers/{id}/files/save-restart",
            post(api::ssh::save_and_restart),
        )
        .route(
            "/api/printers/{id}/files/upload",
            post(api::ssh::upload_file),
        )
        .route("/api/printers/{id}/files/mkdir", post(api::ssh::mkdir))
        .route(
            "/api/printers/{id}/files/rename",
            post(api::ssh::rename_file),
        )
        .route(
            "/api/printers/{id}/shell-macros",
            get(api::ssh::list_macros).post(api::ssh::create_macro),
        )
        .route(
            "/api/printers/{id}/shell-macros/{mid}",
            put(api::ssh::update_macro).delete(api::ssh::delete_macro),
        )
        // Terminal WebSocket
        .route(
            "/ws/printers/{id}/terminal",
            get(api::terminal_ws::terminal_ws),
        )
        .route("/ws/events", get(api::ws::ws_handler))
        // Theme assets (public: not under /api): user fonts + unsupported custom.css.
        .route("/theme/custom.css", get(theme_files::custom_css))
        .route("/theme/fonts/{name}", get(theme_files::font))
        // MCP access per API key (6.5)
        .route("/api/settings/mcp", get(api::mcp::get))
        .route("/api/settings/mcp/keys/{id}", put(api::mcp::put_key))
}

/// Waits for Ctrl+C (all platforms) or SIGTERM (Unix).
async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => { info!("received Ctrl+C, shutting down"); },
        _ = terminate => { info!("received SIGTERM, shutting down"); },
    }
}
