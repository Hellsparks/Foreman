//! Send API (task 3.4): print a Library file on a printer.
//!
//! Modes:
//! - `print_now`: start the print immediately (upload to printer + start).
//! - `queue`: add to the printer's queue (session 24).
//! - `fleet_queue`: add to the fleet queue (session 24).
//!
//! Both queue modes return the item's position and the lane's order.
//!
//! `GET /api/send/check/{file_id}` returns per-printer compatibility results.

use axum::Extension;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use foreman_core::{
    compat::{self, CompatResult, PrinterSnapshot, SendGroup},
    domain::{FileMeta, LibraryEntry, QueueSource},
    error::AppError,
    repo,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::info;
use ts_rs::TS;

use crate::{
    api::queue::{enqueue_plate, QueuePositions},
    auth::AuthCtx,
    state::AppState,
};

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// Request body for `POST /api/send`.
#[derive(Debug, Deserialize)]
pub struct SendRequest {
    /// Library entry id of the file to print.
    pub file_id: i64,
    /// Target printer id (required for `print_now` and `queue`).
    pub printer_id: Option<i64>,
    /// `print_now` | `queue` | `fleet_queue`.
    pub mode: String,
    /// For `print_now`: the user confirms the plate is clear.
    #[serde(default)]
    pub plate_confirm: bool,
    /// For `print_now`: run compat and the upload, then stop before the start
    /// command and report what would have happened. Changes no printer state.
    #[serde(default)]
    pub dry_run: bool,
    /// The file swaps filament by hand (M600); send / queue it anyway.
    #[serde(default)]
    pub accept_manual_swaps: bool,
    /// Bambu: the plate of a multi-plate 3MF to print (1-based; default 1).
    #[serde(default)]
    pub plate: Option<u32>,
    /// Bambu: filaments assigned to slots by hand. Filaments not listed are matched
    /// by what each slot reports.
    #[serde(default)]
    pub slots: Vec<SlotPick>,
    /// Bambu: auto bed levelling before the print (default on).
    #[serde(default)]
    pub bed_levelling: Option<bool>,
    /// Bambu: flow calibration before the print (default off).
    #[serde(default)]
    pub flow_cali: Option<bool>,
    /// Bambu: record a timelapse (default off).
    #[serde(default)]
    pub timelapse: Option<bool>,
    /// For `print_now`: start although no spool is assigned (or none matches), when
    /// that is the only blocker (`CompatResult.without_spool`). The job names no
    /// spool and nothing is deducted ("untracked filament").
    #[serde(default)]
    pub without_spool: bool,
}

/// One filament of the file assigned to a slot on a Bambu printer.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SlotPick {
    /// Filament index in the file (0-based: filament 1 is 0).
    pub tool: u32,
    /// AMS slot (`ams_id * 4 + tray`), or 254 for the external spool.
    pub slot: u32,
}

impl SendRequest {
    fn start_options(&self) -> foreman_core::driver::StartOptions {
        let d = foreman_core::driver::StartOptions::default();
        foreman_core::driver::StartOptions {
            plate: self.plate,
            slots: self.slots.iter().map(|s| (s.tool, s.slot)).collect(),
            bed_levelling: self.bed_levelling.unwrap_or(d.bed_levelling),
            flow_cali: self.flow_cali.unwrap_or(d.flow_cali),
            timelapse: self.timelapse.unwrap_or(d.timelapse),
            md5: None,
        }
    }
}

/// `GET /api/send/check/{file_id}` query.
#[derive(Debug, Deserialize)]
pub struct CheckQuery {
    /// Bambu: check the file as this plate (1-based).
    pub plate: Option<u32>,
}

/// Successful `print_now` response.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SendResult {
    pub ok: bool,
    pub message: String,
    /// True when this was a dry run: the file was uploaded but no print started.
    pub dry_run: bool,
    /// Name of the file on the printer that was (or, on a dry run, would be) started.
    pub file: String,
    /// Printer the file was sent to (null for the fleet queue).
    #[ts(type = "number | null")]
    pub printer_id: Option<i64>,
    /// Queue modes: where the item landed and the lane's new order.
    pub queue: Option<QueuePositions>,
}

/// One row of Send's file step: a print file and how many printers could take it.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SendFile {
    pub entry: LibraryEntry,
    /// Printers in the `now` group (print now, or queue while busy).
    pub now: u32,
    /// Printers in the `fix` group (a spool load or swap first).
    pub fix: u32,
    /// Slicer printer profile the file was sliced for, else the printer model.
    pub sliced_for: Option<String>,
}

/// `GET /api/send/files` query.
#[derive(Debug, Deserialize)]
pub struct FilesQuery {
    /// Words that must all appear in the file name; empty = most recent files.
    #[serde(default)]
    pub q: String,
    /// Rows to return (default 12, at most 20).
    pub limit: Option<usize>,
}

/// Most rows the file step asks compat about in one call.
const FILES_MAX: usize = 20;

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `GET /api/send/files?q=&limit=` — recent / matching print files, each with a
/// compat summary. Only the rows returned are checked, never the whole Library.
pub async fn files(
    State(state): State<AppState>,
    Query(q): Query<FilesQuery>,
) -> Result<Json<Vec<SendFile>>, (StatusCode, Json<serde_json::Value>)> {
    let limit = q.limit.unwrap_or(12).clamp(1, FILES_MAX);
    let entries = state
        .library
        .printable(&q.q, limit)
        .await
        .map_err(api_err)?;
    let snapshots = build_snapshots(&state).await;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let meta = state.library.meta(entry.id).await.map_err(api_err)?;
        let (mut now, mut fix) = (0, 0);
        if let Some(m) = &meta {
            for r in compat::check_all(m, &snapshots) {
                match r.group {
                    SendGroup::Now => now += 1,
                    SendGroup::Fix => fix += 1,
                    SendGroup::Cannot => {}
                }
            }
        }
        let sliced_for = meta.and_then(|m| m.printer_settings_id.or(m.printer_model));
        out.push(SendFile {
            entry,
            now,
            fix,
            sliced_for,
        });
    }
    Ok(Json(out))
}

/// `GET /api/send/check/{file_id}` — compatibility check for every printer.
pub async fn check_file(
    State(state): State<AppState>,
    Path(file_id): Path<i64>,
    Query(q): Query<CheckQuery>,
) -> Result<Json<Vec<CompatResult>>, (StatusCode, Json<serde_json::Value>)> {
    let meta = get_file_meta(&state, file_id)
        .await
        .map_err(api_err)?
        .for_plate(q.plate);

    let snapshots = build_snapshots(&state).await;
    let results = compat::check_all(&meta, &snapshots);
    Ok(Json(results))
}

/// `POST /api/send` — send a file to a printer.
pub async fn send_file(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(req): Json<SendRequest>,
) -> Result<(StatusCode, Json<SendResult>), (StatusCode, Json<serde_json::Value>)> {
    // An STL is a model, not a print: it must be sliced first (same rule as transfers).
    if let Ok(e) = state.library.get(req.file_id).await {
        if e.name.to_ascii_lowercase().ends_with(".stl") {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": format!("{} is an STL: slice it first", e.name) })),
            ));
        }
    }
    if !req.accept_manual_swaps {
        if let Some(n) = crate::projects::manual_swap_colours(&state, req.file_id).await {
            let name = state
                .library
                .get(req.file_id)
                .await
                .map(|e| e.name)
                .unwrap_or_default();
            return Err((
                StatusCode::CONFLICT,
                Json(crate::projects::manual_swaps_body(&name, n)),
            ));
        }
    }
    match req.mode.as_str() {
        "print_now" => print_now(state, req).await,
        "queue" | "fleet_queue" => {
            let lane = if req.mode == "queue" {
                Some(req.printer_id.ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": "printer_id required for queue" })),
                    )
                })?)
            } else {
                None
            };
            let entry = state.library.get(req.file_id).await.map_err(api_err)?;
            let p = enqueue_plate(
                &state,
                req.file_id,
                req.plate,
                lane,
                QueueSource::Manual,
                &ctx.username,
            )
            .await
            .map_err(crate::api::queue::err)?;
            let lane_name = match lane {
                Some(id) => repo::printer::get(&state.foreman_db.pool, id)
                    .await
                    .map(|p| format!("{}'s queue", p.name))
                    .unwrap_or_else(|_| "the printer queue".into()),
                None => "the fleet queue".into(),
            };
            Ok((
                StatusCode::OK,
                Json(SendResult {
                    ok: true,
                    message: format!(
                        "Queued {} in {lane_name} at position {}",
                        entry.name, p.position
                    ),
                    dry_run: false,
                    file: entry.name,
                    printer_id: lane,
                    queue: Some(p),
                }),
            ))
        }
        other => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("unknown mode: {other}") })),
        )),
    }
}

/// Print now: upload the file to the printer's storage and start printing.
async fn print_now(
    state: AppState,
    req: SendRequest,
) -> Result<(StatusCode, Json<SendResult>), (StatusCode, Json<serde_json::Value>)> {
    let printer_id = req.printer_id.ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "printer_id required for print_now" })),
        )
    })?;

    // No scheduler tick may dispatch to this printer while Print now runs.
    let _hold = state.scheduler.hold().await;
    if let Ok(Some(a)) = repo::queue::active_for_printer(&state.foreman_db.pool, printer_id).await {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({
                "error": format!("printer already has a queued job: {} is {}", a.file_name, a.status.as_str()),
            })),
        ));
    }

    // 1. Fetch file details.
    let file_meta = get_file_meta(&state, req.file_id).await.map_err(api_err)?;
    // A multi-plate 3MF is checked as the plate it will print.
    let meta = file_meta.for_plate(req.plate);

    // 2. Run compatibility check.
    let snap = build_snapshot_for(&state, printer_id)
        .await
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "printer not found" })),
            )
        })?;
    let compat_result = compat::check(&meta, &snap);

    // Allow Ready, or Plate if the user confirmed.
    let actions = compat_result.verdict.actions();
    let untracked = req.without_spool && compat_result.without_spool;
    match &compat_result.verdict {
        _ if untracked => {}
        _ if actions.print_now && !actions.needs_plate_confirm => {}
        _ if actions.print_now && req.plate_confirm && req.dry_run => {}
        _ if actions.print_now && req.plate_confirm => {
            // User says plate is clear — mark it and close the "clear the plate" item.
            let _ = repo::printer::set_plate_clear(&state.foreman_db.pool, printer_id, true).await;
            let _ = state.scheduler.clear_plate_attention(printer_id).await;
        }
        other => {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({
                    "error": format!("printer not ready: {}", compat_result.reason),
                    "verdict": other,
                    "reason": compat_result.reason,
                })),
            ));
        }
    }

    // 2b. A Bambu needs its plate's filaments matched to loaded slots before anything
    // is uploaded; a filament nothing loaded can feed stops here, with the reason.
    // Without a spool the slots are the ones the AMS reports, matched as usual, or
    // else the file's own order (filament 1 → slot 1).
    // A file that names its spool (a swatch) prints from the slot that spool is in.
    let mut opts = req.start_options();
    for (tool, slot) in compat::pinned_slots(&file_meta, &snap.loaded) {
        if !opts.slots.iter().any(|(t, _)| *t == tool) {
            opts.slots.push((tool, slot));
        }
    }
    let resolved =
        crate::bambu_send::resolve(&snap.printer, &file_meta, snap.status.as_ref(), opts);
    let resolved = match resolved {
        Err(_) if untracked => crate::bambu_send::resolve_in_file_order(
            &snap.printer,
            &file_meta,
            snap.status.as_ref(),
            req.start_options(),
        ),
        r => r,
    };
    let start_opts = resolved.map_err(|e| {
        (
            StatusCode::CONFLICT,
            Json(json!({ "error": e.to_string(), "reason": e.to_string() })),
        )
    })?;
    // A dry run on a Bambu writes nothing to its SD card: it reports the plan instead.
    if req.dry_run && snap.printer.firmware == foreman_core::domain::FirmwareKind::Bambu {
        let mapping = foreman_core::drivers::bambu_control::build_mapping(&start_opts.slots);
        let name = state
            .library
            .get(req.file_id)
            .await
            .map(|e| e.name)
            .map_err(api_err)?;
        return Ok((
            StatusCode::OK,
            Json(SendResult {
                ok: true,
                message: format!(
                    "Dry run: nothing uploaded. Would print plate {} of {name} with ams_mapping {:?} (use_ams {}); start command not sent",
                    start_opts.plate.unwrap_or(1),
                    mapping.array,
                    mapping.use_ams
                ),
                dry_run: true,
                file: name,
                printer_id: Some(printer_id),
                queue: None,
            }),
        ));
    }

    // 3. Read the file from the Library.
    let entry = state.library.get(req.file_id).await.map_err(api_err)?;
    let abs_path = state
        .library
        .file_path(req.file_id)
        .await
        .map_err(api_err)?;
    // A Bambu start carries the file's MD5.
    let start_opts = crate::bambu_send::with_md5(&snap.printer, &abs_path, start_opts)
        .await
        .map_err(api_err)?;

    // 4. Get the printer's storage and upload the file.
    let (_name, storage) = state
        .driver_manager
        .storage(printer_id)
        .await
        .ok_or_else(|| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "printer has no accessible storage" })),
            )
        })?;

    // On the printer a swatch reads "Swatch SIM test spool PLA"; the job keeps the
    // Library name (it carries the swatch's filament).
    let dest_name = crate::exports::printer_file_name(state.tracking.store(), &entry.name).await;
    let progress = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    // The printer may store it under another name (PrusaLink: 8.3); start by its path,
    // show `dest_name`.
    let start_path = storage
        .upload_to_print(&dest_name, &abs_path, progress)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("upload failed: {e}") })),
            )
        })?;

    if req.dry_run {
        info!(printer_id, file = %dest_name, "print_now dry run: uploaded, start skipped");
        return Ok((
            StatusCode::OK,
            Json(SendResult {
                ok: true,
                message: format!(
                    "Dry run: uploaded {dest_name} to printer {printer_id}; would start printing it (start command not sent)"
                ),
                dry_run: true,
                file: dest_name,
                printer_id: Some(printer_id),
                queue: None,
            }),
        ));
    }

    // 5. Start the print.
    let driver = state
        .driver_manager
        .get_driver(printer_id)
        .await
        .ok_or_else(|| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "no driver for printer" })),
            )
        })?;
    state
        .scheduler
        .expect_start(printer_id, start_opts.slots.clone(), untracked)
        .await;
    driver
        .start_print_with(&start_path, &start_opts)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("start_print failed: {e}") })),
            )
        })?;

    info!(printer_id, file = %dest_name, path = %start_path, "print_now: print started");

    // 6. Mark plate as not clear (a print is starting).
    let _ = repo::printer::set_plate_clear(&state.foreman_db.pool, printer_id, false).await;
    state
        .scheduler
        .job_sent(printer_id, req.file_id, &entry.name)
        .await;
    state.scheduler.queue_changed(Some(printer_id));

    Ok((
        StatusCode::OK,
        Json(SendResult {
            ok: true,
            message: format!("Printing {} on printer {}", dest_name, printer_id),
            dry_run: false,
            file: dest_name,
            printer_id: Some(printer_id),
            queue: None,
        }),
    ))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Get the full parsed metadata for a library file.
async fn get_file_meta(state: &AppState, file_id: i64) -> Result<FileMeta, AppError> {
    let details = state.library.details(file_id).await?;
    details.meta.ok_or_else(|| {
        AppError::InvalidInput("file has no parsed metadata (not a printable file?)".into())
    })
}

/// Build a compatibility snapshot for a single printer.
pub(crate) async fn build_snapshot_for(
    state: &AppState,
    printer_id: i64,
) -> Option<PrinterSnapshot> {
    let printer = repo::printer::get(&state.foreman_db.pool, printer_id)
        .await
        .ok()?;
    Some(crate::spools::snapshot(&state.driver_manager, &state.tracking, printer).await)
}

/// Build compatibility snapshots for all printers.
pub(crate) async fn build_snapshots(state: &AppState) -> Vec<PrinterSnapshot> {
    let printers = repo::printer::list(&state.foreman_db.pool)
        .await
        .unwrap_or_default();
    let mut snaps = Vec::with_capacity(printers.len());
    for p in printers {
        snaps.push(crate::spools::snapshot(&state.driver_manager, &state.tracking, p).await);
    }
    snaps
}

fn api_err(e: AppError) -> (StatusCode, Json<serde_json::Value>) {
    let status = match &e {
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": e.to_string() })))
}
