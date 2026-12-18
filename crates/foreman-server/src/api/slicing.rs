//! Slicing with OrcaSlicer (docs/slicer.md). Not the OctoPrint upload for
//! desktop slicers: that is `api::slicers`.
//!
//! - `GET  /api/slicing/status` — Orca found or not, how and why; preset count
//! - `POST /api/slicing/rescan` — search again (after installing or updating Orca)
//! - `PUT  /api/slicing/config` — `{orca_path}`: an Orca binary to try first
//! - `GET  /api/slicing/presets` — machine / process / filament presets
//! - `POST /api/slicing/presets/import` — copy the owner's Orca user presets
//! - `POST /api/slicing/presets/upload?name=` — a `.orca_printer` / `.orca_filament`
//!   / `.zip` / `.json` preset bundle (raw body)
//! - `GET/PUT/DELETE /api/slicing/printers/{id}` — the printer's presets, with a suggestion
//! - `GET/PUT /api/slicing/printers/{id}/gcode` — its own start/end G-code, its macros
//! - `POST /api/slicing/inspect` — `{library_id}` → size and flat faces
//! - `POST /api/slicing/settings` — the merged settings a slice would use
//! - `GET  /api/slicing/schema` — every setting Foreman can change
//! - `GET/POST /api/slicing/jobs` — slice jobs / start one
//! - `GET  /api/slicing/jobs/{id}` — one job
//! - `POST /api/slicing/jobs/{id}/cancel`, `/save`; `DELETE /api/slicing/jobs/{id}` (discard)
//! - `POST /api/slicing/jobs/{id}/queue-plates` — `{printer_id, as_project}`: one print per plate
//! - `GET  /api/slicing/jobs/{id}/gcode?plate=N` — G-code preview
//! - `GET  /api/slicing/jobs/{id}/file` — the pending `.gcode.3mf`
//! - `POST /api/slicing/swatch` — slice a swatch, centred, and save it (Send-ready)

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use foreman_core::{
    error::AppError,
    repo::{self, slicer::PrinterMapping},
    slicer::{
        datadir::owner_orca_dirs,
        job::SliceJobInfo,
        presets::{self, ImportReport, PresetEntry},
        settings::{self, SettingValue, SettingsSchema},
        OrcaStatus,
    },
};
use serde::Deserialize;
use serde_json::Value;

use super::ssh::{ApiError, ApiResult};
use crate::{
    slicing::{
        self as svc, MappingView, SaveRequest, SettingsRequest, SliceRequest, SlicingStatus,
        SwatchRequest, ORCA_PATH_KEY,
    },
    state::AppState,
};

/// Largest preset bundle accepted.
pub const UPLOAD_LIMIT: usize = 32 * 1024 * 1024;

pub async fn status(State(s): State<AppState>) -> Json<SlicingStatus> {
    Json(s.slicing.status(&s.foreman_db.pool).await)
}

pub async fn rescan(State(s): State<AppState>) -> Json<OrcaStatus> {
    Json(s.slicing.rescan(&s.foreman_db.pool).await)
}

#[derive(Debug, Deserialize)]
pub struct ConfigBody {
    /// Empty or null = search only.
    pub orca_path: Option<String>,
}

pub async fn put_config(
    State(s): State<AppState>,
    Json(b): Json<ConfigBody>,
) -> ApiResult<Json<OrcaStatus>> {
    let path = b.orca_path.unwrap_or_default();
    let path = path.trim();
    if !path.is_empty() && !std::path::Path::new(path).is_absolute() {
        return Err(
            AppError::InvalidInput("Give the full path to the OrcaSlicer program.".into()).into(),
        );
    }
    repo::setting::set(&s.foreman_db.pool, ORCA_PATH_KEY, path).await?;
    Ok(Json(s.slicing.rescan(&s.foreman_db.pool).await))
}

pub async fn presets_list(State(s): State<AppState>) -> Json<Vec<PresetEntry>> {
    Json(s.slicing.presets().await)
}

/// Copy the owner's Orca user presets (their files are only read).
pub async fn presets_import(State(s): State<AppState>) -> ApiResult<Json<ImportReport>> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    let dd = s.slicing.datadir().clone();
    let report = tokio::task::spawn_blocking(move || {
        let mut all = ImportReport::default();
        for dir in owner_orca_dirs(home.as_deref()) {
            if !dir.join("user").is_dir() {
                continue;
            }
            let r = presets::import_owner_presets(&dd, &dir);
            all.imported.extend(r.imported);
            all.skipped.extend(r.skipped);
        }
        all
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Json(report))
}

#[derive(Debug, Deserialize)]
pub struct UploadQuery {
    pub name: String,
}

pub async fn presets_upload(
    State(s): State<AppState>,
    Query(q): Query<UploadQuery>,
    body: Bytes,
) -> ApiResult<Json<ImportReport>> {
    if body.is_empty() {
        return Err(AppError::InvalidInput("The file is empty.".into()).into());
    }
    let dd = s.slicing.datadir().clone();
    let r = tokio::task::spawn_blocking(move || presets::import_bundle(&dd, &q.name, &body))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;
    Ok(Json(r))
}

/// One printer's mapping, as the list gives it.
#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct MappedPrinter {
    #[ts(type = "number")]
    pub printer_id: i64,
    pub mapping: PrinterMapping,
}

pub async fn list_printers(State(s): State<AppState>) -> ApiResult<Json<Vec<MappedPrinter>>> {
    let all = repo::slicer::list(&s.foreman_db.pool).await?;
    Ok(Json(
        all.into_iter()
            .map(|(printer_id, mapping)| MappedPrinter {
                printer_id,
                mapping,
            })
            .collect(),
    ))
}

pub async fn get_printer(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<MappingView>> {
    Ok(Json(svc::mapping_view(&s, id).await?))
}

pub async fn put_printer(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(m): Json<PrinterMapping>,
) -> ApiResult<Json<MappingView>> {
    Ok(Json(svc::put_mapping(&s, id, m).await?))
}

#[derive(Debug, Deserialize)]
pub struct NozzleQuery {
    /// Nozzle size in mm.
    pub nozzle: Option<f64>,
}

/// Remove one nozzle's mapping (`?nozzle=0.6`), or all of the printer's.
pub async fn delete_printer(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<NozzleQuery>,
) -> ApiResult<Json<MappingView>> {
    repo::slicer::delete(&s.foreman_db.pool, id, q.nozzle).await?;
    Ok(Json(svc::mapping_view(&s, id).await?))
}

/// The printer's start/end G-code (`?nozzle=` picks the preset to compare with).
pub async fn get_printer_gcode(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<NozzleQuery>,
) -> ApiResult<Json<svc::GcodeView>> {
    Ok(Json(svc::gcode_view(&s, id, q.nozzle).await?))
}

/// Save the printer's own start/end G-code (null or empty: the preset's).
pub async fn put_printer_gcode(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(g): Json<svc::PrinterGcode>,
) -> ApiResult<Json<svc::GcodeView>> {
    Ok(Json(svc::put_printer_gcode(&s, id, g).await?))
}

#[derive(Debug, Deserialize)]
pub struct InspectBody {
    pub library_id: i64,
}

pub async fn inspect(
    State(s): State<AppState>,
    Json(b): Json<InspectBody>,
) -> ApiResult<Json<Value>> {
    Ok(Json(svc::inspect(&s, b.library_id).await?))
}

pub async fn settings_values(
    State(s): State<AppState>,
    Json(b): Json<SettingsRequest>,
) -> ApiResult<Json<Vec<SettingValue>>> {
    Ok(Json(svc::settings_for(&s, b).await?))
}

pub async fn schema() -> Json<&'static SettingsSchema> {
    Json(settings::schema())
}

pub async fn jobs(State(s): State<AppState>) -> Json<Vec<SliceJobInfo>> {
    Json(s.slicing.jobs().await)
}

pub async fn start(
    State(s): State<AppState>,
    Json(b): Json<SliceRequest>,
) -> ApiResult<Json<SliceJobInfo>> {
    Ok(Json(svc::start(&s, b).await?))
}

pub async fn job(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<SliceJobInfo>> {
    Ok(Json(s.slicing.job(&id).await?))
}

pub async fn cancel(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<SliceJobInfo>> {
    Ok(Json(s.slicing.cancel(&id).await?))
}

pub async fn discard(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<SliceJobInfo>> {
    Ok(Json(s.slicing.discard(&id).await?))
}

pub async fn save(
    State(s): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<SliceJobInfo>> {
    // No body = defaults.
    let req: SaveRequest = if body.iter().all(u8::is_ascii_whitespace) {
        SaveRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| AppError::InvalidInput(format!("Bad save request: {e}")))?
    };
    Ok(Json(svc::save(&s, &id, req).await?))
}

/// `POST /api/slicing/jobs/{id}/queue-plates` — every plate as its own print
/// (saves the slice first), optionally as a Project.
pub async fn queue_plates(
    State(s): State<AppState>,
    axum::Extension(ctx): axum::Extension<crate::auth::AuthCtx>,
    Path(id): Path<String>,
    Json(req): Json<svc::QueuePlatesRequest>,
) -> ApiResult<Json<svc::QueuePlatesResult>> {
    if req.as_project && !ctx.can(foreman_core::permissions::Permission::ProjectsEdit) {
        return Err(AppError::Forbidden("Needs: Edit projects".into()).into());
    }
    Ok(Json(svc::queue_plates(&s, &id, req, &ctx.username).await?))
}

#[derive(Debug, Deserialize)]
pub struct PlateQuery {
    #[serde(default = "first")]
    pub plate: u32,
}

fn first() -> u32 {
    1
}

async fn stream(path: &std::path::Path, content_type: &str, name: &str) -> ApiResult<Response> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::from(AppError::Internal(e.to_string())))?;
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((
        [
            (header::CONTENT_TYPE, content_type.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{}\"", name.replace('"', "")),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        body,
    )
        .into_response())
}

pub async fn gcode(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PlateQuery>,
) -> ApiResult<Response> {
    let path = s.slicing.gcode_path(&id, q.plate).await?;
    stream(
        &path,
        "text/plain; charset=utf-8",
        &format!("plate_{}.gcode", q.plate),
    )
    .await
}

pub async fn file(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Response> {
    let (path, name) = s.slicing.three_mf_path(&id).await?;
    stream(&path, "application/octet-stream", &name).await
}

pub async fn swatch(
    State(s): State<AppState>,
    Json(b): Json<SwatchRequest>,
) -> ApiResult<Json<SliceJobInfo>> {
    Ok(Json(svc::swatch(&s, b).await?))
}

/// The qualities offered for a printer at a nozzle (`?nozzle=0.6`; default: the
/// printer's current nozzle).
pub async fn printer_processes(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<NozzleQuery>,
) -> ApiResult<Json<svc::ProcessList>> {
    Ok(Json(svc::process_list(&s, id, q.nozzle).await?))
}
