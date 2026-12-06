//! `GET /api/search?q=…&limit=…`: the command palette's search (see `crate::search`).

use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;

use super::spools::{err, ApiErr};
use crate::{
    search::{self, SearchResults},
    state::AppState,
};

/// Hits per kind when `limit` is not given, and the most allowed.
const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 20;

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

pub async fn search(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<SearchResults>, ApiErr> {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    search::search(&state, &q.q, limit)
        .await
        .map(Json)
        .map_err(err)
}
