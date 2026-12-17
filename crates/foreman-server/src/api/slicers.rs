//! "Connect your slicer": one OctoPrint URL (the server's own address) for every
//! printer, each printer's slicer key, and the last upload sent to it.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use foreman_core::{auth, domain::ApiKey, error::AppError, repo};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{info, warn};
use ts_rs::TS;

use crate::{
    api::{
        auth::forbid_api_key,
        library::{allow_slicer_print, ApiError},
    },
    auth::AuthCtx,
    state::AppState,
};

const LAST_UPLOAD_PREFIX: &str = "slicer.last_upload.";

/// The last file a slicer uploaded to one printer.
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
    /// The printer's slicer key (never the secret), if one was made.
    pub key: Option<ApiKey>,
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
    let keys = auth::list_api_keys(pool).await?;
    for p in repo::printer::list(pool).await? {
        let last_upload = repo::setting::get(pool, &key(p.id))
            .await?
            .and_then(|v| serde_json::from_str(&v).ok());
        printers.push(SlicerPrinter {
            id: p.id,
            key: keys.iter().find(|k| k.printer_id == Some(p.id)).cloned(),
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

/// `POST /api/slicers/{id}/key` — make (or replace) a printer's slicer key. The
/// secret is only in this response; Foreman keeps a hash.
pub async fn make_key(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Extension(ctx): Extension<AuthCtx>,
) -> Result<Response, ApiError> {
    if let Some(r) = forbid_api_key(&ctx) {
        return Ok(r);
    }
    let pool = &state.foreman_db.pool;
    let printer = repo::printer::get(pool, id).await?;
    let (key, secret) = auth::create_user_printer_key(pool, id, &printer.name, ctx.user_id).await?;
    info!(printer_id = id, "slicer key created");
    Ok((
        StatusCode::CREATED,
        Json(json!({ "key": key, "secret": secret })),
    )
        .into_response())
}
