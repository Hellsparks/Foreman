//! "Connect your slicer": each printer's own OctoPrint base URL
//! (`/slicer/{id}`) and the last upload a slicer sent to it.

use axum::{extract::State, Json};
use foreman_core::{error::AppError, repo};
use serde::{Deserialize, Serialize};
use tracing::warn;
use ts_rs::TS;

use crate::{
    api::library::{allow_slicer_print, ApiError},
    state::AppState,
};

const LAST_UPLOAD_PREFIX: &str = "slicer.last_upload.";

/// The last file a slicer uploaded to one printer's URL.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SlicerUpload {
    /// RFC 3339.
    pub at: String,
    pub file: String,
    /// "Upload and print" that joined the printer's queue.
    pub queued: bool,
    /// Why an "Upload and print" was only stored.
    pub note: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SlicerPrinter {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    /// Added to a server address to make this printer's slicer URL.
    pub path: String,
    pub last_upload: Option<SlicerUpload>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SlicerOverview {
    /// Addresses a slicer can reach this server on, best first.
    pub urls: Vec<String>,
    pub allow_slicer_print: bool,
    pub printers: Vec<SlicerPrinter>,
}

fn key(printer_id: i64) -> String {
    format!("{LAST_UPLOAD_PREFIX}{printer_id}")
}

/// Remember the upload for the printer's status line. Never fails the upload.
pub(crate) async fn record(state: &AppState, printer_id: i64, upload: &SlicerUpload) {
    let res = match serde_json::to_string(upload) {
        Ok(v) => repo::setting::set(&state.foreman_db.pool, &key(printer_id), &v).await,
        Err(e) => Err(AppError::Internal(e.to_string())),
    };
    if let Err(e) = res {
        warn!(printer_id, "slicer: could not record the last upload: {e}");
    }
}

/// Printer ids are reused after a delete, so the next printer must not inherit this.
pub(crate) async fn forget(state: &AppState, printer_id: i64) {
    if let Err(e) = repo::setting::set(&state.foreman_db.pool, &key(printer_id), "").await {
        warn!(printer_id, "slicer: could not clear the last upload: {e}");
    }
}

/// `GET /api/slicers`
pub async fn overview(State(state): State<AppState>) -> Result<Json<SlicerOverview>, ApiError> {
    let pool = &state.foreman_db.pool;
    let mut printers = Vec::new();
    for p in repo::printer::list(pool).await? {
        let last_upload = repo::setting::get(pool, &key(p.id))
            .await?
            .and_then(|v| serde_json::from_str(&v).ok());
        printers.push(SlicerPrinter {
            id: p.id,
            path: format!("/slicer/{}", p.id),
            name: p.name,
            last_upload,
        });
    }
    Ok(Json(SlicerOverview {
        urls: crate::setup::slicer_urls(&state),
        allow_slicer_print: allow_slicer_print(&state).await,
        printers,
    }))
}
