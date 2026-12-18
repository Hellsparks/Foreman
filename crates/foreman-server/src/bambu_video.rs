//! The X1 / X2D / H2D chamber camera: H.264 from the printer's RTSPS stream, passed
//! through undecoded for the browser to decode (WebCodecs).
//!
//! `GET /api/printers/{id}/video` streams records, one per frame:
//! `u8 flags` (bit 0: keyframe), `u32` RTP timestamp (90 kHz), `u8` codec string length
//! and the codec string (`avc1.PPCCLL`, keyframes only, else 0), `u32` length and the
//! Annex-B data; integers big-endian. Foreman holds one printer session and fans it out;
//! a new viewer first gets the frames since the last keyframe. The access code stays in
//! the server.

use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foreman_core::drivers::bambu_rtsp::{AccessUnit, RtspConn};
use tokio::sync::broadcast;
use tracing::{debug, info};

use crate::state::AppState;

/// Frames kept for a new viewer (since the last keyframe), at most.
const MAX_GOP: usize = 600;

type Record = Arc<Vec<u8>>;

/// One frame as the browser reads it.
pub fn record(au: &AccessUnit, codec: Option<&str>) -> Vec<u8> {
    let codec = if au.key { codec.unwrap_or("") } else { "" };
    let codec = &codec.as_bytes()[..codec.len().min(255)];
    let mut r = Vec::with_capacity(au.data.len() + 10 + codec.len());
    r.push(u8::from(au.key));
    r.extend_from_slice(&au.ts.to_be_bytes());
    r.push(codec.len() as u8);
    r.extend_from_slice(codec);
    r.extend_from_slice(&(au.data.len() as u32).to_be_bytes());
    r.extend_from_slice(&au.data);
    r
}

fn is_key(r: &[u8]) -> bool {
    r.first().is_some_and(|f| f & 1 != 0)
}

struct Feed {
    tx: broadcast::Sender<Record>,
    gop: Mutex<Vec<Record>>,
}

#[derive(Default)]
struct VideoHub {
    feeds: Mutex<HashMap<i64, Arc<Feed>>>,
}

static HUB: LazyLock<Arc<VideoHub>> = LazyLock::new(Arc::default);

impl VideoHub {
    /// The frames since the last keyframe and a receiver for the next ones; starts the
    /// printer session for the first viewer. It ends when the last viewer is gone.
    fn subscribe(
        self: &Arc<Self>,
        printer_id: i64,
        host: String,
        code: String,
    ) -> (Vec<Record>, broadcast::Receiver<Record>) {
        let mut feeds = self.feeds.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(f) = feeds.get(&printer_id) {
            // Under the GOP lock: no frame lands between the copy and the subscribe.
            let gop = f.gop.lock().unwrap_or_else(|p| p.into_inner());
            return (gop.clone(), f.tx.subscribe());
        }
        let (tx, rx) = broadcast::channel(120);
        let feed = Arc::new(Feed {
            tx,
            gop: Mutex::new(Vec::new()),
        });
        feeds.insert(printer_id, Arc::clone(&feed));
        let hub = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            info!(printer_id, "bambu video: session open");
            let run = || -> Result<(), foreman_core::error::AppError> {
                let mut conn = RtspConn::connect(&host, &code, Duration::from_secs(8))?;
                while feed.tx.receiver_count() > 0 {
                    let au = conn.next_frame()?;
                    let rec: Record = Arc::new(record(&au, conn.codec().as_deref()));
                    let mut gop = feed.gop.lock().unwrap_or_else(|p| p.into_inner());
                    if au.key {
                        gop.clear();
                    }
                    if gop.len() < MAX_GOP {
                        gop.push(Arc::clone(&rec));
                    }
                    let _ = feed.tx.send(rec);
                }
                Ok(())
            };
            if let Err(e) = run() {
                debug!(printer_id, "bambu video: session ended: {e}");
            }
            hub.feeds
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&printer_id);
            info!(printer_id, "bambu video: session closed");
        });
        (Vec::new(), rx)
    }
}

/// `GET /api/printers/{id}/video`.
pub async fn video(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let (host, code) = match crate::bambu_camera::lan_login(&state, id).await {
        Ok(l) => l,
        Err(r) => return *r,
    };
    let caps = state.driver_manager.get_capabilities(id).await;
    if caps.and_then(|c| c.camera_type).as_deref() != Some("rtsp") {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "this printer's camera is not a video stream" })),
        )
            .into_response();
    }
    let (gop, rx) = HUB.subscribe(id, host, code);
    // State: frames to send first, the receiver, and whether a lag left the viewer
    // waiting for a keyframe.
    let body = futures_util::stream::unfold(
        (gop.into_iter(), rx, false),
        |(mut first, mut rx, mut need_key)| async move {
            if let Some(r) = first.next() {
                return Some((Ok::<_, Infallible>(r.to_vec()), (first, rx, need_key)));
            }
            loop {
                match rx.recv().await {
                    Ok(r) => {
                        if need_key && !is_key(&r) {
                            continue;
                        }
                        need_key = false;
                        return Some((Ok(r.to_vec()), (first, rx, need_key)));
                    }
                    // A slow viewer skips to the next keyframe.
                    Err(broadcast::error::RecvError::Lagged(_)) => need_key = true,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(body),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_layout() {
        let au = AccessUnit {
            key: true,
            ts: 0x0102_0304,
            data: vec![0, 0, 0, 1, 0x65],
        };
        let r = record(&au, Some("avc1.640028"));
        assert_eq!(&r[..6], &[1, 1, 2, 3, 4, 11]);
        assert_eq!(&r[6..17], b"avc1.640028");
        assert_eq!(&r[17..21], &[0, 0, 0, 5]);
        assert!(is_key(&r));
        let p = record(&AccessUnit { key: false, ..au }, Some("avc1.640028"));
        assert_eq!(&p[..10], &[0, 1, 2, 3, 4, 0, 0, 0, 0, 5]);
        assert!(!is_key(&p));
    }
}
