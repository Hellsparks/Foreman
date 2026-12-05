//! Which Klipper printers have their own web UI (Mainsail / Fluidd) and where.
//!
//! The address comes from `compat::native_ui_candidate`; this module checks that a
//! Mainsail or Fluidd page really answers there and remembers the answer, so the
//! printer list never waits on a printer more than once per [`FOUND_TTL`].

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use foreman_core::compat::{web_ui_kind, NativeUi};
use tokio::sync::Mutex;

/// How long a found web UI is trusted before it is checked again (in the background).
const FOUND_TTL: Duration = Duration::from_secs(600);
/// How long "nothing there" is trusted (the printer may just be booting).
const MISSING_TTL: Duration = Duration::from_secs(60);
/// One check never holds the printer list longer than this.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
/// Enough of the page to find its `<title>`.
const MAX_BODY: usize = 64 * 1024;

/// A web UI that answered: its kind and whether it may be framed.
type Found = (&'static str, bool);

#[derive(Clone)]
struct Entry {
    kind: Option<Found>,
    checked: Instant,
    refreshing: bool,
}

/// Probe results per candidate URL.
#[derive(Default)]
pub struct NativeUiCache {
    entries: Mutex<HashMap<String, Entry>>,
}

impl NativeUiCache {
    /// The web UI at `candidate`, if one answers. The first lookup of a URL waits for
    /// the check (at most [`PROBE_TIMEOUT`]); later ones answer from memory and
    /// refresh stale entries in the background.
    pub async fn lookup(
        self: &Arc<Self>,
        client: &reqwest::Client,
        candidate: &str,
    ) -> Option<NativeUi> {
        let found = |kind: Option<Found>| {
            kind.map(|(k, frameable)| NativeUi {
                kind: k.to_owned(),
                url: candidate.to_owned(),
                frameable,
            })
        };
        let cached = self.entries.lock().await.get(candidate).cloned();
        match cached {
            Some(e) => {
                let ttl = if e.kind.is_some() {
                    FOUND_TTL
                } else {
                    MISSING_TTL
                };
                if e.checked.elapsed() >= ttl && !e.refreshing {
                    self.mark_refreshing(candidate).await;
                    let me = Arc::clone(self);
                    let client = client.clone();
                    let url = candidate.to_owned();
                    tokio::spawn(async move {
                        let kind = probe(&client, &url).await;
                        me.store(&url, kind).await;
                    });
                }
                found(e.kind)
            }
            None => {
                let kind = probe(client, candidate).await;
                self.store(candidate, kind).await;
                found(kind)
            }
        }
    }

    async fn mark_refreshing(&self, url: &str) {
        if let Some(e) = self.entries.lock().await.get_mut(url) {
            e.refreshing = true;
        }
    }

    async fn store(&self, url: &str, kind: Option<Found>) {
        self.entries.lock().await.insert(
            url.to_owned(),
            Entry {
                kind,
                checked: Instant::now(),
                refreshing: false,
            },
        );
    }
}

/// Whether response headers let another page frame this one (`X-Frame-Options`,
/// CSP `frame-ancestors`).
pub fn frameable(headers: &reqwest::header::HeaderMap) -> bool {
    let xfo = headers
        .get("x-frame-options")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_ascii_lowercase());
    if matches!(xfo.as_deref(), Some("deny" | "sameorigin")) {
        return false;
    }
    let csp = headers
        .get_all("content-security-policy")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .map(|d| d.trim().to_ascii_lowercase())
        .find(|d| d.starts_with("frame-ancestors"));
    csp.is_none_or(|d| d.split_whitespace().skip(1).any(|s| s == "*"))
}

/// GET the page and read its title.
async fn probe(client: &reqwest::Client, url: &str) -> Option<Found> {
    let fetch = async {
        let mut resp = client.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let can_frame = frameable(resp.headers());
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = resp.chunk().await {
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_BODY {
                break;
            }
        }
        web_ui_kind(&foreman_core::compat::page_text(&body)).map(|k| (k, can_frame))
    };
    let kind = tokio::time::timeout(PROBE_TIMEOUT, fetch)
        .await
        .ok()
        .flatten();
    tracing::debug!(url, ?kind, "native ui probe");
    kind
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};

    async fn serve(body: &'static str) -> String {
        let app = Router::new().route("/", get(move || async move { axum::response::Html(body) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}/")
    }

    #[tokio::test]
    async fn finds_mainsail_and_remembers_missing() {
        let cache = Arc::new(NativeUiCache::default());
        let client = reqwest::Client::new();
        let mainsail = serve("<!doctype html><title>Mainsail</title>").await;
        let other = serve("<title>Moonraker</title>").await;
        assert_eq!(
            cache.lookup(&client, &mainsail).await,
            Some(NativeUi {
                kind: "Mainsail".into(),
                url: mainsail.clone(),
                frameable: true,
            })
        );
        assert_eq!(cache.lookup(&client, &other).await, None);
        // Nothing listening: no button, and no wait past the timeout.
        let t0 = Instant::now();
        assert_eq!(cache.lookup(&client, "http://127.0.0.1:9/").await, None);
        assert!(t0.elapsed() <= PROBE_TIMEOUT + Duration::from_millis(500));
        // Answers now come from memory.
        assert_eq!(cache.entries.lock().await.len(), 3);
    }

    #[test]
    fn framing_headers() {
        use reqwest::header::{HeaderMap, HeaderValue};
        let h = |pairs: &[(&'static str, &'static str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.append(*k, HeaderValue::from_static(v));
            }
            m
        };
        assert!(frameable(&h(&[])));
        assert!(!frameable(&h(&[("x-frame-options", "sameorigin")])));
        assert!(!frameable(&h(&[("x-frame-options", "DENY")])));
        assert!(!frameable(&h(&[(
            "content-security-policy",
            "default-src 'self'; frame-ancestors 'self'"
        )])));
        assert!(frameable(&h(&[(
            "content-security-policy",
            "frame-ancestors *"
        )])));
    }
}
