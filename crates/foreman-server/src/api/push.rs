//! Phone notifications (Web Push).
//!
//! - `GET    /api/push` — the server's public key and the subscribed devices
//! - `POST   /api/push/subscriptions` — add or refresh a device
//! - `PATCH  /api/push/subscriptions/{id}` — `{events}`
//! - `DELETE /api/push/subscriptions/{id}`
//! - `POST   /api/push/subscriptions/{id}/test` — send one now

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use foreman_core::{
    error::AppError,
    repo::push::{self as repo, NewSubscription, PushSubscription},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::spools::{err, ApiErr};
use crate::{
    push::{DEFAULT_EVENTS, EVENTS},
    state::AppState,
};

/// One subscribed browser or phone.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PushDevice {
    #[ts(type = "number")]
    pub id: i64,
    /// Lets the browser tell which entry is itself.
    pub endpoint: String,
    pub label: String,
    pub events: Vec<String>,
    pub created_at: String,
    pub last_ok_at: Option<String>,
    pub last_error: Option<String>,
}

impl From<PushSubscription> for PushDevice {
    fn from(s: PushSubscription) -> Self {
        Self {
            id: s.id,
            endpoint: s.endpoint,
            label: s.label,
            events: s.events,
            created_at: s.created_at,
            last_ok_at: s.last_ok_at,
            last_error: s.last_error,
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PushOverview {
    /// The `applicationServerKey` to subscribe with (base64url).
    pub public_key: String,
    pub devices: Vec<PushDevice>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewPushDevice {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    /// The address the app was opened at; notification links use it.
    pub origin: String,
    pub label: String,
}

#[derive(Debug, Deserialize)]
pub struct EventsBody {
    events: Vec<String>,
}

pub async fn overview(State(s): State<AppState>) -> Result<Json<PushOverview>, ApiErr> {
    Ok(Json(PushOverview {
        public_key: s.push.public_key().await.map_err(err)?,
        devices: repo::list(&s.foreman_db.pool)
            .await
            .map_err(err)?
            .into_iter()
            .map(PushDevice::from)
            .collect(),
    }))
}

pub async fn subscribe(
    State(s): State<AppState>,
    Json(b): Json<NewPushDevice>,
) -> Result<Json<PushDevice>, ApiErr> {
    let origin = s
        .push
        .check(&b.endpoint, &b.p256dh, &b.auth, &b.origin)
        .map_err(err)?;
    let label: String = b.label.trim().chars().take(60).collect();
    let defaults = DEFAULT_EVENTS.map(str::to_owned);
    let device = repo::upsert(
        &s.foreman_db.pool,
        &NewSubscription {
            endpoint: &b.endpoint,
            p256dh: &b.p256dh,
            auth: &b.auth,
            origin: &origin,
            label: if label.is_empty() { "Device" } else { &label },
            events: None,
            default_events: &defaults,
        },
    )
    .await
    .map_err(err)?;
    Ok(Json(device.into()))
}

pub async fn set_events(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(b): Json<EventsBody>,
) -> Result<Json<PushDevice>, ApiErr> {
    if let Some(unknown) = b.events.iter().find(|e| !EVENTS.contains(&e.as_str())) {
        return Err(err(AppError::InvalidInput(format!(
            "unknown event {unknown}"
        ))));
    }
    let device = repo::set_events(&s.foreman_db.pool, id, &b.events)
        .await
        .map_err(err)?;
    Ok(Json(device.into()))
}

pub async fn remove(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiErr> {
    repo::delete(&s.foreman_db.pool, id).await.map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn test(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiErr> {
    let device = repo::get(&s.foreman_db.pool, id).await.map_err(err)?;
    s.push
        .deliver(
            &device,
            "Foreman test notification",
            Some("Notifications work on this device."),
            "foreman-test",
            1,
        )
        .await
        .map_err(err)?;
    Ok(StatusCode::NO_CONTENT)
}
