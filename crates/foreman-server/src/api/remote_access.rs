//! `GET /api/remote-access` and `POST /api/remote-access/check`. Both only read;
//! the checked address comes from Tailscale, never from the request.

use axum::{extract::State, Json};

use crate::{
    remote_access::{self, RemoteAccess, RemoteCheck, TailscaleState},
    state::AppState,
};

pub async fn get(State(state): State<AppState>) -> Json<RemoteAccess> {
    let ts = remote_access::detect().await;
    let serving = published(&ts).await;
    Json(remote_access::overview(
        ts,
        serving,
        &state.info.bound_host(),
        state.info.port,
    ))
}

pub async fn check(State(state): State<AppState>) -> Json<RemoteCheck> {
    let ts = remote_access::detect().await;
    let serving = published(&ts).await;
    Json(
        remote_access::check(
            &state.http_client,
            &ts,
            serving.as_deref(),
            &state.info.bound_host(),
            state.info.port,
            &state.info.server_id,
        )
        .await,
    )
}

/// What Tailscale Serve already publishes; asked only while Tailscale is connected.
async fn published(ts: &remote_access::Tailscale) -> Option<Vec<remote_access::ServeEntry>> {
    if ts.state == TailscaleState::Running {
        remote_access::serve_status().await
    } else {
        None
    }
}
