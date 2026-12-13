//! External filament database endpoints — mirrors `spoolman/api/v1/externaldb.py`.
//! The data is in [`crate::catalogue`].

use axum::{
    extract::{Query, State},
    http::{header, HeaderName},
    response::IntoResponse,
    Json,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{api::error::ApiResult, catalogue::Loaded, error::SpoolmanError, state::AppState};

const JSON: (header::HeaderName, &str) = (header::CONTENT_TYPE, "application/json");

/// The catalogue, parsed off the async threads on first use.
async fn loaded(state: &AppState) -> Result<std::sync::Arc<Loaded>, SpoolmanError> {
    let catalogue = state.catalogue.clone();
    tokio::task::spawn_blocking(move || catalogue.loaded())
        .await
        .map_err(|e| SpoolmanError::Config(format!("catalogue: {e}")))
}

/// GET {base_path}/api/v1/external/filament
pub async fn get_filaments(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(([JSON], loaded(&state).await?.filaments_json.clone()))
}

/// GET {base_path}/api/v1/external/material
pub async fn get_materials(State(state): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(([JSON], loaded(&state).await?.materials_json.clone()))
}

#[derive(Debug, Deserialize)]
pub struct FilamentSearchQuery {
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// GET {base_path}/api/v1/external/filament/search
pub async fn search_filaments(
    State(state): State<AppState>,
    Query(q): Query<FilamentSearchQuery>,
) -> ApiResult<impl IntoResponse> {
    let invalid = |m: &str| SpoolmanError::ValidationError(m.to_owned());
    let query = q.query.ok_or_else(|| invalid("query is required"))?;
    let limit = q.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(invalid("limit must be between 1 and 100").into());
    }
    let offset = q.offset.unwrap_or(0);
    if offset < 0 {
        return Err(invalid("offset must not be negative").into());
    }
    let catalogue = loaded(&state).await?;
    let (items, total) = catalogue.search(&query, limit as usize, offset as usize);
    // Upstream leaves unset values out here (not in the full file).
    let items: Vec<Value> = items
        .into_iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .map(|mut v| {
            if let Value::Object(map) = &mut v {
                map.retain(|_, v| !v.is_null());
            }
            v
        })
        .collect();
    Ok((
        [(HeaderName::from_static("x-total-count"), total.to_string())],
        Json(items),
    ))
}
