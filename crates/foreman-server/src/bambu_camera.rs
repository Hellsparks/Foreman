//! The Bambu chamber camera, proxied (docs/12 step 6).
//!
//! The printer takes one or two camera sessions, so Foreman holds one per printer and
//! fans its frames out to every viewer: `GET /api/printers/{id}/stream` (MJPEG) and the
//! snapshot, which reuses a fresh frame when a stream is running. The access code stays
//! in the server: the browser only gets pictures.

use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foreman_core::{
    compat::Reach,
    domain::FirmwareKind,
    drivers::bambu_camera::{self, CameraConn},
    error::AppError,
};
use tokio::sync::broadcast;
use tracing::{debug, info};

use crate::state::AppState;

/// A frame younger than this answers a snapshot without a new camera session.
const FRESH: Duration = Duration::from_secs(3);

type Frame = Arc<Vec<u8>>;

struct Feed {
    tx: broadcast::Sender<Frame>,
    latest: Mutex<Option<(Instant, Frame)>>,
}

/// The running camera feeds, one per printer.
#[derive(Default)]
pub struct CameraHub {
    feeds: Mutex<HashMap<i64, Arc<Feed>>>,
}

static HUB: LazyLock<Arc<CameraHub>> = LazyLock::new(Arc::default);

impl CameraHub {
    /// A receiver for the printer's frames; starts the camera session when it is the
    /// first one. The session ends by itself when the last receiver is gone.
    fn subscribe(
        self: &Arc<Self>,
        printer_id: i64,
        host: String,
        code: String,
    ) -> broadcast::Receiver<Frame> {
        let mut feeds = self.feeds.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(f) = feeds.get(&printer_id) {
            return f.tx.subscribe();
        }
        let (tx, rx) = broadcast::channel(2);
        let feed = Arc::new(Feed {
            tx,
            latest: Mutex::new(None),
        });
        feeds.insert(printer_id, Arc::clone(&feed));
        let hub = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            info!(printer_id, "bambu camera: session open");
            let run = || -> Result<(), AppError> {
                let mut conn = CameraConn::connect(&host, &code, Duration::from_secs(8))?;
                while feed.tx.receiver_count() > 0 {
                    let frame: Frame = Arc::new(conn.next_frame()?);
                    *feed.latest.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some((Instant::now(), Arc::clone(&frame)));
                    let _ = feed.tx.send(frame);
                }
                Ok(())
            };
            if let Err(e) = run() {
                debug!(printer_id, "bambu camera: session ended: {e}");
            }
            hub.feeds
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&printer_id);
            info!(printer_id, "bambu camera: session closed");
        });
        rx
    }

    /// The newest frame, when a feed is running and it is fresh.
    fn fresh_frame(&self, printer_id: i64) -> Option<Frame> {
        let feeds = self.feeds.lock().unwrap_or_else(|p| p.into_inner());
        let latest = feeds.get(&printer_id)?.latest.lock().ok()?.clone()?;
        (latest.0.elapsed() < FRESH).then_some(latest.1)
    }
}

/// Host and access code of a Bambu printer reached over LAN, or why not.
pub(crate) async fn lan_login(
    state: &AppState,
    id: i64,
) -> Result<(String, String), Box<Response>> {
    let fail = |code: StatusCode, msg: &str| {
        Box::new((code, Json(serde_json::json!({ "error": msg }))).into_response())
    };
    let p = foreman_core::repo::printer::get(&state.foreman_db.pool, id)
        .await
        .map_err(|e| fail(StatusCode::NOT_FOUND, &e.to_string()))?;
    if p.firmware != FirmwareKind::Bambu {
        return Err(fail(StatusCode::NOT_FOUND, "not a Bambu printer"));
    }
    if state.driver_manager.reach(id).await != Reach::Lan {
        return Err(fail(
            StatusCode::NOT_FOUND,
            "the camera is only reachable over LAN",
        ));
    }
    match (p.primary_url, p.access_code) {
        (Some(h), Some(c)) if !h.is_empty() && !c.is_empty() => Ok((h, c)),
        _ => Err(fail(
            StatusCode::NOT_FOUND,
            "the printer has no address or access code",
        )),
    }
}

/// One JPEG from the printer's camera, or `None` when this is not a Bambu on LAN
/// (the caller then tries the other camera sources). `Some(Err)`: the camera failed.
pub async fn snapshot(state: &AppState, id: i64) -> Option<Response> {
    let (host, code) = lan_login(state, id).await.ok()?;
    // X1 / X2D / H2D: video only (`/video`); Foreman decodes no frames.
    let caps = state.driver_manager.get_capabilities(id).await;
    if caps.and_then(|c| c.camera_type).as_deref() == Some("rtsp") {
        return Some(
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "this camera only streams video" })),
            )
                .into_response(),
        );
    }
    let frame = match HUB.fresh_frame(id) {
        Some(f) => Ok((*f).clone()),
        None => bambu_camera::snapshot(&host, &code).await,
    };
    Some(match frame {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    })
}

/// `GET /api/printers/{id}/stream`: the camera as MJPEG (`multipart/x-mixed-replace`).
pub async fn stream(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let (host, code) = match lan_login(&state, id).await {
        Ok(l) => l,
        Err(r) => return *r,
    };
    let rx = HUB.subscribe(id, host, code);
    let body = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(frame) => {
                    let mut part = format!(
                        "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                        frame.len()
                    )
                    .into_bytes();
                    part.extend_from_slice(&frame);
                    part.extend_from_slice(b"\r\n");
                    return Some((Ok::<_, Infallible>(part), rx));
                }
                // A slow viewer skips frames.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    (
        [
            (
                header::CONTENT_TYPE,
                "multipart/x-mixed-replace; boundary=frame",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(body),
    )
        .into_response()
}
