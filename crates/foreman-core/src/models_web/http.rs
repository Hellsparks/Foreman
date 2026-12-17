//! The one HTTP client of the Models tab: a polite per-host limiter and a response cache.
//!
//! Limits (doc 24 decision 6): at most 2 requests a second and 4 in flight per host;
//! after a 429 or 5xx the host waits 1 s, doubling to 60 s, until a call succeeds.
//! The user agent is a plain `Foreman/<version>` (the probe showed neither API needs a
//! browser one); a site's challenge page is reported as [`WebError::Challenge`], never
//! worked around.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::{io::AsyncWriteExt as _, sync::Semaphore};
use tracing::debug;

use super::WebError;

pub const USER_AGENT: &str = concat!("Foreman/", env!("CARGO_PKG_VERSION"));

/// Spacing between request starts on one host (2 per second).
const MIN_GAP: Duration = Duration::from_millis(500);
const IN_FLIGHT: usize = 4;
const BACKOFF_FIRST: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(30);
/// Cached responses kept at most (oldest dropped first).
const CACHE_MAX: usize = 400;

/// How long a response may be served from the cache.
pub mod ttl {
    use std::time::Duration;
    pub const FEED: Duration = Duration::from_secs(10 * 60);
    pub const DETAIL: Duration = Duration::from_secs(60 * 60);
    pub const CATEGORIES: Duration = Duration::from_secs(7 * 24 * 60 * 60);
}

#[derive(Debug)]
struct HostGate {
    in_flight: Arc<Semaphore>,
    /// (earliest next start, current back-off).
    next: tokio::sync::Mutex<(Instant, Option<Duration>)>,
}

impl HostGate {
    fn new() -> Self {
        Self {
            in_flight: Arc::new(Semaphore::new(IN_FLIGHT)),
            next: tokio::sync::Mutex::new((Instant::now(), None)),
        }
    }
}

#[derive(Debug)]
struct Cached {
    at: Instant,
    ttl: Duration,
    value: Value,
}

/// Health of one host (W10): last success, last failure.
#[derive(Debug, Clone, Default, serde::Serialize, ts_rs::TS)]
#[ts(export, rename = "ModelSiteHealth")]
pub struct HostHealth {
    pub host: String,
    pub last_ok_at: Option<String>,
    pub last_error_at: Option<String>,
    pub last_error: Option<String>,
}

/// Shared by both adapters and the image proxy. Cheap to clone.
#[derive(Debug, Clone)]
pub struct WebClient {
    http: reqwest::Client,
    gates: Arc<Mutex<HashMap<String, Arc<HostGate>>>>,
    cache: Arc<Mutex<HashMap<String, Cached>>>,
    health: Arc<Mutex<HashMap<String, HostHealth>>>,
    /// Tests: no spacing between requests.
    no_gap: bool,
}

/// What a GET or POST answered, before JSON parsing.
pub struct Answer {
    pub status: u16,
    pub text: String,
}

impl WebClient {
    pub fn new() -> Result<Self, WebError> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| WebError::Unreachable(format!("http client: {e}")))?;
        Ok(Self {
            http,
            gates: Arc::default(),
            cache: Arc::default(),
            health: Arc::default(),
            no_gap: false,
        })
    }

    /// Tests: requests are not spaced out (the limiter's in-flight cap stays).
    pub fn without_gap(mut self) -> Self {
        self.no_gap = true;
        self
    }

    fn gate(&self, host: &str) -> Arc<HostGate> {
        let mut g = self.gates.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(
            g.entry(host.to_owned())
                .or_insert_with(|| Arc::new(HostGate::new())),
        )
    }

    /// Wait for this host's turn; returns the in-flight permit.
    async fn turn(&self, host: &str) -> Result<tokio::sync::OwnedSemaphorePermit, WebError> {
        let gate = self.gate(host);
        let permit = Arc::clone(&gate.in_flight)
            .acquire_owned()
            .await
            .map_err(|_| WebError::Unreachable("limiter closed".into()))?;
        let mut next = gate.next.lock().await;
        let now = Instant::now();
        if next.0 > now {
            tokio::time::sleep(next.0 - now).await;
        }
        let gap = if self.no_gap { Duration::ZERO } else { MIN_GAP };
        next.0 = Instant::now() + gap;
        Ok(permit)
    }

    /// Record a call's outcome for back-off and health.
    async fn outcome(&self, host: &str, result: Result<u16, &str>) {
        let gate = self.gate(host);
        self.note_health(host, result);
        let busy = matches!(result, Ok(s) if s == 429 || s >= 500);
        let mut next = gate.next.lock().await;
        if busy {
            let wait = next.1.map_or(BACKOFF_FIRST, |d| (d * 2).min(BACKOFF_MAX));
            debug!(host, wait_s = wait.as_secs(), "models web: backing off");
            next.1 = Some(wait);
            next.0 = Instant::now() + wait;
        } else if result.is_ok() {
            next.1 = None;
        }
    }

    fn note_health(&self, host: &str, result: Result<u16, &str>) {
        let now = chrono::Utc::now().to_rfc3339();
        let mut health = self.health.lock().unwrap_or_else(|p| p.into_inner());
        let h = health.entry(host.to_owned()).or_insert_with(|| HostHealth {
            host: host.to_owned(),
            ..Default::default()
        });
        match result {
            // A 4xx other than 429 is the site answering (not found, signed out).
            Ok(s) if s != 429 && s < 500 => {
                h.last_ok_at = Some(now);
            }
            Ok(s) => {
                h.last_error_at = Some(now);
                h.last_error = Some(format!("HTTP {s}"));
            }
            Err(e) => {
                h.last_error_at = Some(now);
                h.last_error = Some(e.to_owned());
            }
        }
    }

    pub fn health(&self) -> Vec<HostHealth> {
        let mut v: Vec<HostHealth> = self
            .health
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        v.sort_by(|a, b| a.host.cmp(&b.host));
        v
    }

    fn cached(&self, key: &str) -> Option<Value> {
        let c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        c.get(key)
            .filter(|e| e.at.elapsed() < e.ttl)
            .map(|e| e.value.clone())
    }

    fn store(&self, key: String, ttl: Duration, value: Value) {
        let mut c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        c.retain(|_, e| e.at.elapsed() < e.ttl);
        if c.len() >= CACHE_MAX {
            if let Some(oldest) = c.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone()) {
                c.remove(&oldest);
            }
        }
        c.insert(
            key,
            Cached {
                at: Instant::now(),
                ttl,
                value,
            },
        );
    }

    /// Forget every cached response (tests, "refresh" in the UI later).
    pub fn clear_cache(&self) {
        self.cache.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// One request through the limiter. `bearer` is sent as `Authorization`, never logged.
    pub async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<&Value>,
        bearer: Option<&str>,
    ) -> Result<Answer, WebError> {
        let host = host_of(url)?;
        let _permit = self.turn(&host).await?;
        let mut req = self.http.request(method, url);
        if let Some(b) = body {
            req = req.json(b);
        }
        if let Some(t) = bearer {
            req = req.bearer_auth(t);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("could not reach {host}: {}", without_url(&e));
                self.outcome(&host, Err(&msg)).await;
                return Err(WebError::Unreachable(msg));
            }
        };
        let status = resp.status().as_u16();
        let text = match resp.text().await {
            Ok(t) => t,
            Err(e) => {
                let msg = format!("{host}: {}", without_url(&e));
                self.outcome(&host, Err(&msg)).await;
                return Err(WebError::Unreachable(msg));
            }
        };
        self.outcome(&host, Ok(status)).await;
        Ok(Answer { status, text })
    }

    /// GET JSON, served from the cache for `ttl` (None = never cached). Any non-2xx is
    /// an error; adapters that need the body of an error use [`send`](Self::send).
    pub async fn get_json(&self, url: &str, ttl: Option<Duration>) -> Result<Value, WebError> {
        if ttl.is_some() {
            if let Some(v) = self.cached(url) {
                return Ok(v);
            }
        }
        let a = self.send(reqwest::Method::GET, url, None, None).await?;
        let v = json_or_error(&host_of(url)?, &a)?;
        if let Some(t) = ttl {
            self.store(url.to_owned(), t, v.clone());
        }
        Ok(v)
    }

    /// POST JSON (GraphQL queries), cached by URL + body for `ttl`.
    pub async fn post_json(
        &self,
        url: &str,
        body: &Value,
        ttl: Option<Duration>,
        bearer: Option<&str>,
    ) -> Result<Value, WebError> {
        // Signed-in answers are never cached (they may differ per account).
        let key = (ttl.is_some() && bearer.is_none()).then(|| format!("{url}\n{body}"));
        if let Some(k) = &key {
            if let Some(v) = self.cached(k) {
                return Ok(v);
            }
        }
        let a = self
            .send(reqwest::Method::POST, url, Some(body), bearer)
            .await?;
        if bearer.is_some() && a.status == 401 {
            return Err(WebError::TokenRejected(format!(
                "{} refused the sign-in",
                host_of(url)?
            )));
        }
        let v = json_or_error(&host_of(url)?, &a)?;
        if let (Some(k), Some(t)) = (key, ttl) {
            self.store(k, t, v.clone());
        }
        Ok(v)
    }

    /// Stream a file to `dest`, counting bytes into `progress`. Returns the size.
    /// `max_bytes` stops a runaway download.
    pub async fn download(
        &self,
        url: &str,
        dest: &Path,
        max_bytes: u64,
        progress: &std::sync::atomic::AtomicU64,
    ) -> Result<u64, WebError> {
        let host = host_of(url)?;
        let _permit = self.turn(&host).await?;
        let resp = match self
            .http
            .get(url)
            .timeout(Duration::from_secs(30 * 60))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("could not reach {host}: {}", without_url(&e));
                self.outcome(&host, Err(&msg)).await;
                return Err(WebError::Unreachable(msg));
            }
        };
        let status = resp.status().as_u16();
        self.outcome(&host, Ok(status)).await;
        if !(200..300).contains(&status) {
            return Err(match status {
                403 | 404 | 410 => WebError::Unreachable(format!(
                    "download link refused (HTTP {status}); it may have expired, try Import again"
                )),
                418 | 429 => WebError::LimitReached(format!("download refused (HTTP {status})")),
                _ => WebError::Unreachable(format!("download failed (HTTP {status})")),
            });
        }
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| WebError::Unreachable(format!("temp file: {e}")))?;
        let mut stream = resp.bytes_stream();
        let mut total = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|e| WebError::Unreachable(format!("download: {}", without_url(&e))))?;
            total += chunk.len() as u64;
            if total > max_bytes {
                return Err(WebError::Invalid(format!(
                    "download is larger than {} MB",
                    max_bytes >> 20
                )));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| WebError::Unreachable(format!("write: {e}")))?;
            progress.store(total, std::sync::atomic::Ordering::Relaxed);
        }
        file.flush()
            .await
            .map_err(|e| WebError::Unreachable(format!("write: {e}")))?;
        Ok(total)
    }

    /// GET raw bytes and the content type (image proxy).
    pub async fn get_bytes(
        &self,
        url: &str,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, String), WebError> {
        let host = host_of(url)?;
        let _permit = self.turn(&host).await?;
        let resp = match self.http.get(url).send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("could not reach {host}: {}", without_url(&e));
                self.outcome(&host, Err(&msg)).await;
                return Err(WebError::Unreachable(msg));
            }
        };
        let status = resp.status().as_u16();
        self.outcome(&host, Ok(status)).await;
        if status == 404 {
            return Err(WebError::NotFound("image not found".into()));
        }
        if !(200..300).contains(&status) {
            return Err(WebError::Unreachable(format!("image: HTTP {status}")));
        }
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let mut out = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| WebError::Unreachable(format!("image: {}", without_url(&e))))?;
            if out.len() + chunk.len() > max_bytes {
                return Err(WebError::Invalid("image too large".into()));
            }
            out.extend_from_slice(&chunk);
        }
        Ok((out, ctype))
    }
}

pub fn host_of(url: &str) -> Result<String, WebError> {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?.to_owned();
            Some(match u.port() {
                Some(p) => format!("{host}:{p}"),
                None => host,
            })
        })
        .ok_or_else(|| WebError::Invalid(format!("not a URL: {url}")))
}

/// reqwest errors print the URL, which may carry a signed query: drop it.
fn without_url(e: &reqwest::Error) -> String {
    let mut s = e.to_string();
    if let Some(u) = e.url() {
        s = s.replace(u.as_str(), u.path());
    }
    s
}

/// A Cloudflare interstitial ("Just a moment...").
pub fn is_challenge(text: &str) -> bool {
    let head: String = text
        .chars()
        .take(4000)
        .collect::<String>()
        .to_ascii_lowercase();
    head.contains("<title>just a moment")
        || head.contains("cf-chl")
        || head.contains("challenge-platform")
}

/// Parse a 2xx JSON answer; word everything else.
pub fn json_or_error(host: &str, a: &Answer) -> Result<Value, WebError> {
    if is_challenge(&a.text) {
        return Err(WebError::Challenge(format!(
            "{host} answered with a browser check; open the site instead"
        )));
    }
    match a.status {
        200..=299 => serde_json::from_str(&a.text).map_err(|_| {
            WebError::Unreachable(format!(
                "{host} sent something that is not JSON (HTTP {})",
                a.status
            ))
        }),
        404 => Err(WebError::NotFound(format!("{host}: not found"))),
        429 => Err(WebError::RateLimited(format!(
            "{host} asks Foreman to slow down; try again in a minute"
        ))),
        s => Err(WebError::Unreachable(format!("{host} answered HTTP {s}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_pages_are_recognised() {
        assert!(is_challenge(
            "<!DOCTYPE html><html><head><title>Just a moment...</title>"
        ));
        assert!(!is_challenge(r#"{"hits":[]}"#));
    }

    #[test]
    fn hosts_keep_ports() {
        assert_eq!(
            host_of("http://127.0.0.1:8080/x").ok().as_deref(),
            Some("127.0.0.1:8080")
        );
        assert_eq!(
            host_of("https://api.bambulab.com/v1").ok().as_deref(),
            Some("api.bambulab.com")
        );
        assert!(host_of("nope").is_err());
    }

    #[tokio::test]
    async fn limiter_spaces_requests_per_host() {
        let c = WebClient::new().expect("client");
        let t0 = Instant::now();
        for _ in 0..3 {
            let _p = c.turn("example.invalid").await.expect("turn");
        }
        // Three starts on one host: at least two gaps of 500 ms.
        assert!(
            t0.elapsed() >= Duration::from_millis(1000),
            "{:?}",
            t0.elapsed()
        );
        // Another host is not held up by the first.
        let t1 = Instant::now();
        let _p = c.turn("other.invalid").await.expect("turn");
        assert!(t1.elapsed() < Duration::from_millis(200));
    }

    #[tokio::test]
    async fn busy_answers_back_off_and_success_resets() {
        let c = WebClient::new().expect("client").without_gap();
        c.outcome("h.invalid", Ok(429)).await;
        c.outcome("h.invalid", Ok(503)).await;
        {
            let gate = c.gate("h.invalid");
            let next = gate.next.lock().await;
            assert_eq!(next.1, Some(Duration::from_secs(2)));
        }
        c.outcome("h.invalid", Ok(200)).await;
        let gate = c.gate("h.invalid");
        assert_eq!(gate.next.lock().await.1, None);
        let h = c.health();
        assert_eq!(h[0].last_error.as_deref(), Some("HTTP 503"));
        assert!(h[0].last_ok_at.is_some());
    }

    #[test]
    fn cache_expires() {
        let c = WebClient::new().expect("client");
        c.store("k".into(), Duration::from_secs(60), serde_json::json!(1));
        c.store("old".into(), Duration::ZERO, serde_json::json!(2));
        assert_eq!(c.cached("k"), Some(serde_json::json!(1)));
        assert_eq!(c.cached("old"), None);
    }
}
