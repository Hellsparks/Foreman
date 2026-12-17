//! REST endpoints for printer management.
//!
//! - `GET  /api/printers`                     — list all printers with last-known status
//! - `POST /api/printers`                     — add a new printer (starts its driver)
//! - `DELETE /api/printers/:id`               — remove a printer (stops its driver)
//! - `POST /api/printers/:id/trust-new-cert`  — clear TLS fingerprint (TOFU re-pin)

use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use foreman_core::{
    domain::{CreatePrinter, FirmwareKind, Printer, UsageReporter},
    events::PrinterStatus,
    host_spool::{moonraker_link, MoonrakerLink},
};
use serde::Serialize;

use crate::state::AppState;

/// A printer record enriched with live status and active path info.
#[derive(Debug, Serialize)]
pub struct PrinterWithStatus {
    #[serde(flatten)]
    pub printer: Printer,
    pub status: Option<PrinterStatus>,
    /// Index of the currently active connection path (0 = primary).
    pub active_path_index: Option<i64>,
    /// Display name of the currently active connection path.
    pub active_path_name: Option<String>,
    /// Set when Foreman can't send, start, pause, resume or cancel prints here.
    pub control_unsupported: Option<&'static str>,
    /// Kind of the active connection path ("lan" | "cloud").
    pub reach: foreman_core::compat::Reach,
    /// What the UI may offer here (driver + active path).
    pub capabilities: foreman_core::compat::PrinterFeatures,
    /// The printer's own web UI (Mainsail / Fluidd); set exactly when
    /// `capabilities.native_ui` is.
    pub native_ui: Option<foreman_core::compat::NativeUi>,
    /// What's loaded and who reports filament use (doc 11).
    pub filament: foreman_core::host_spool::FilamentCaps,
}

/// `GET /api/printers`
pub async fn list_printers(State(state): State<AppState>) -> impl IntoResponse {
    let pool = &state.foreman_db.pool;
    match foreman_core::repo::printer::list(pool).await {
        Ok(printers) => {
            let statuses = state.driver_manager.get_all_statuses().await;
            let mut result: Vec<PrinterWithStatus> = Vec::with_capacity(printers.len());
            for p in printers {
                let status = statuses.get(&p.id).cloned();
                let active = state.driver_manager.get_active_path(p.id).await;
                let active_path_index = active.as_ref().map(|(i, _)| *i as i64);
                let active_url = active.as_ref().map(|(_, path)| path.url.clone());
                let active_path_name = active.map(|(_, path)| path.name);
                let reach = state.driver_manager.reach(p.id).await;
                let control_unsupported = foreman_core::compat::control_unsupported(&p, reach);
                // A snapshot, or a video-only camera (X1 / X2D / H2D over RTSPS).
                let has_webcam = state
                    .driver_manager
                    .get_capabilities(p.id)
                    .await
                    .is_some_and(|c| {
                        let video = c.camera_type.as_deref() == Some("rtsp");
                        c.webcams
                            .iter()
                            .any(|w| w.snapshot_url.is_some() || (video && w.stream_url.is_some()))
                    });
                // The web UI sits on the address Foreman reaches the printer at now.
                let conn_url = active_url
                    .or_else(|| p.primary_url.clone())
                    .unwrap_or_default();
                let native_ui = match foreman_core::compat::native_ui_candidate(
                    &p.firmware,
                    &conn_url,
                    reach,
                ) {
                    Some(c) => state.native_ui.lookup(&state.http_client, &c).await,
                    None => None,
                };
                let capabilities = foreman_core::compat::printer_features(
                    &p,
                    reach,
                    has_webcam,
                    native_ui.is_some(),
                );
                let host_reports = match p.firmware {
                    FirmwareKind::Octoprint => {
                        crate::host_link::state(&state.driver_manager, &state.tracking, p.id)
                            .await
                            .is_some_and(|h| h.reports_to_foreman())
                    }
                    FirmwareKind::Moonraker => {
                        let caps = state.driver_manager.get_capabilities(p.id).await;
                        let own = crate::host_link::own_spoolman(&state.tracking)
                            .await
                            .unwrap_or_default();
                        // The same rule a job's reporter is decided by.
                        p.usage_reporter != UsageReporter::Foreman
                            && moonraker_link(
                                caps.as_ref().and_then(|c| c.spoolman_connected),
                                caps.as_ref().and_then(|c| c.spoolman_url.as_deref()),
                                &own,
                            ) == MoonrakerLink::Foreman
                    }
                    _ => false,
                };
                let filament = foreman_core::host_spool::printer_filament_caps(
                    &p,
                    host_reports,
                    state.tracking.mode().tracks_spools(),
                );
                result.push(PrinterWithStatus {
                    filament,
                    printer: p.redacted(),
                    status,
                    active_path_index,
                    active_path_name,
                    control_unsupported,
                    reach,
                    // Only what the capability allows (a Bambu never gets one).
                    native_ui: native_ui.filter(|_| capabilities.native_ui),
                    capabilities,
                });
            }
            (
                StatusCode::OK,
                Json(serde_json::to_value(result).unwrap_or_default()),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /api/printers`
pub async fn create_printer(
    State(state): State<AppState>,
    Json(req): Json<CreatePrinter>,
) -> impl IntoResponse {
    let pool = &state.foreman_db.pool;
    match foreman_core::repo::printer::create(pool, req).await {
        Ok(printer) => {
            // Start the driver for the new printer (not with printer connections off).
            if !state.drivers_enabled {
                tracing::info!(
                    printer_id = printer.id,
                    "printer added; drivers are off, not connecting"
                );
            } else if let Err(e) = state.driver_manager.start_driver(&printer).await {
                tracing::warn!(
                    printer_id = printer.id,
                    "driver start failed (printer created): {e}"
                );
            }
            (
                StatusCode::CREATED,
                Json(serde_json::to_value(printer.redacted()).unwrap_or_default()),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// `DELETE /api/printers/:id`
pub async fn delete_printer(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    // Stop the driver first.
    state.driver_manager.stop_driver(id).await;
    state.ssh_pool.close(id).await;

    let pool = &state.foreman_db.pool;
    match foreman_core::repo::printer::delete(pool, id).await {
        Ok(()) => {
            crate::api::slicers::forget(&state, id).await;
            if let Err(e) = foreman_core::notify::remove(pool, id).await {
                tracing::warn!(printer_id = id, "forget notification rules: {e}");
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// `GET /api/printers/:id/snapshot`
///
/// Proxies the first webcam snapshot URL found in the printer's cached
/// capabilities.  Returns 404 if no snapshot URL is available.
/// Used by the UI to refresh camera thumbnails every 10 s without exposing
/// the raw camera URL to the browser (avoids CORS issues).
pub async fn snapshot(State(state): State<AppState>, Path(id): Path<i64>) -> impl IntoResponse {
    // A camera set by hand comes first: a snapshot URL or one frame of its MJPEG stream.
    if let Ok(p) = foreman_core::repo::printer::get(&state.foreman_db.pool, id).await {
        if let Some(url) = p.camera_url.as_deref() {
            return match foreman_core::camera::grab_frame(&state.http_client, url).await {
                Ok(f) => (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, f.content_type),
                        (header::CACHE_CONTROL, "no-store".to_owned()),
                    ],
                    f.bytes,
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response(),
            };
        }
    }
    // A Bambu over LAN: one frame from its JPEG stream, proxied (the access code stays here).
    if let Some(r) = crate::bambu_camera::snapshot(&state, id).await {
        return r;
    }
    let Some(snapshot_url) = state.driver_manager.get_snapshot_url(id).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no snapshot URL for this printer" })),
        )
            .into_response();
    };

    match state
        .http_client
        .get(&snapshot_url)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        Ok(resp) => {
            let content_type = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("image/jpeg")
                .to_owned();
            match resp.bytes().await {
                Ok(bytes) => (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, content_type)],
                    bytes,
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response(),
            }
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct CameraTest {
    pub url: String,
    /// The printer whose stored camera password a masked URL (`user:••••@`) means.
    #[serde(default)]
    pub printer_id: Option<i64>,
}

/// `POST /api/printers/camera-test` `{url, printer_id?}`: the picture the URL gives
/// (the Test button in printer settings), or `{error}` saying why there is none.
pub async fn camera_test(
    State(state): State<AppState>,
    Json(req): Json<CameraTest>,
) -> impl IntoResponse {
    let stored = match req.printer_id {
        Some(id) => foreman_core::repo::printer::get(&state.foreman_db.pool, id)
            .await
            .ok()
            .and_then(|p| p.camera_url),
        None => None,
    };
    let url = foreman_core::domain::restore_url_password(req.url.trim(), stored.as_deref());
    match foreman_core::camera::grab_frame(&state.http_client, &url).await {
        Ok(f) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, f.content_type),
                (header::CACHE_CONTROL, "no-store".to_owned()),
            ],
            f.bytes,
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /api/printers/:id/trust-new-cert`
///
/// Clears the stored TLS certificate fingerprint so the next connection
/// will TOFU-pin the new cert. Use when a printer's cert has changed
/// (e.g. firmware update).
pub async fn trust_new_cert(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> impl IntoResponse {
    let pool = &state.foreman_db.pool;

    // Stop the driver so it reconnects with the new cert.
    state.driver_manager.stop_driver(id).await;

    match foreman_core::repo::printer::clear_tls_fingerprint(pool, id).await {
        Ok(()) => {
            // Restart the driver — it will TOFU-pin the new cert.
            match foreman_core::repo::printer::get(pool, id).await {
                Ok(printer) => {
                    if let Err(e) = state.driver_manager.start_driver(&printer).await {
                        tracing::warn!(printer_id = id, "driver restart after trust-new-cert: {e}");
                    }
                }
                Err(e) => {
                    tracing::warn!(printer_id = id, "could not reload printer: {e}");
                }
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
