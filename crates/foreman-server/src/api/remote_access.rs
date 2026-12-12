//! `GET /api/remote-access` and `POST /api/remote-access/check`. Both only read;
//! the checked address comes from Tailscale, never from the request.

use axum::{extract::State, Json};

use crate::{
    remote_access::{self, RemoteAccess, RemoteCheck},
    state::AppState,
};

pub async fn get(State(state): State<AppState>) -> Json<RemoteAccess> {
    let ts = remote_access::detect().await;
    Json(remote_access::overview(
        ts,
        &state.info.bound_host(),
        state.info.port,
    ))
}

pub async fn check(State(state): State<AppState>) -> Json<RemoteCheck> {
    let ts = remote_access::detect().await;
    Json(remote_access::check(&state.http_client, &ts, &state.info.server_id).await)
}
