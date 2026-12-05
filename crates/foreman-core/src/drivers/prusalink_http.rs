//! HTTP to PrusaLink: HTTP Digest (RFC 7616, MD5; with or without `qop=auth`), or
//! an `X-Api-Key` on printers set up with an API key.
//!
//! Prusa firmware answers `401` with `WWW-Authenticate: Digest realm="Printer API",
//! nonce="…", stale=false` (no `qop`). The challenge is kept and reused; a `401` (a
//! new or stale nonce, e.g. after the printer restarted) refreshes it and the
//! request is sent once more.

use std::{path::PathBuf, time::Duration};

use tokio::sync::Mutex;

use crate::error::AppError;

/// How Foreman logs in to PrusaLink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrusaAuth {
    Digest { user: String, password: String },
    ApiKey(String),
    None,
}

impl PrusaAuth {
    /// From stored printer fields: a password means Digest (user `maker` when none
    /// is stored), else an API key, else nothing.
    pub fn from_fields(user: Option<&str>, password: Option<&str>, api_key: Option<&str>) -> Self {
        let t = |s: Option<&str>| {
            s.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        match (t(password), t(api_key)) {
            (Some(password), _) => Self::Digest {
                user: t(user).unwrap_or_else(|| "maker".into()),
                password,
            },
            (None, Some(k)) => Self::ApiKey(k),
            (None, None) => Self::None,
        }
    }
}

/// A Digest challenge from `WWW-Authenticate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    /// The server offers `qop=auth`.
    pub qop_auth: bool,
    /// `stale=true`: the nonce expired, the login itself was fine.
    pub stale: bool,
}

/// Parse `Digest realm="…", nonce="…", …` (None for other schemes or no nonce).
pub fn parse_challenge(header: &str) -> Option<Challenge> {
    let h = header.trim();
    let rest = h
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("digest"))
        .map(|_| &h[6..])?;
    let mut realm = String::new();
    let mut nonce = None;
    let mut opaque = None;
    let mut qop_auth = false;
    let mut stale = false;
    let mut algorithm_ok = true;
    for (k, v) in auth_params(rest) {
        match k.to_ascii_lowercase().as_str() {
            "realm" => realm = v,
            "nonce" => nonce = Some(v),
            "opaque" => opaque = Some(v),
            "qop" => qop_auth = v.split(',').any(|q| q.trim().eq_ignore_ascii_case("auth")),
            "stale" => stale = v.eq_ignore_ascii_case("true"),
            "algorithm" => algorithm_ok = v.eq_ignore_ascii_case("md5"),
            _ => {}
        }
    }
    if !algorithm_ok {
        return None;
    }
    Some(Challenge {
        realm,
        nonce: nonce?,
        opaque,
        qop_auth,
        stale,
    })
}

/// `k=v` / `k="v, with commas"` pairs.
fn auth_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let key: String = std::iter::from_fn(|| chars.next_if(|c| *c != '=' && *c != ','))
            .collect::<String>()
            .trim()
            .to_owned();
        if key.is_empty() {
            break;
        }
        if chars.next_if_eq(&'=').is_none() {
            continue;
        }
        let mut val = String::new();
        if chars.next_if_eq(&'"').is_some() {
            while let Some(c) = chars.next() {
                match c {
                    '\\' => {
                        if let Some(n) = chars.next() {
                            val.push(n);
                        }
                    }
                    '"' => break,
                    c => val.push(c),
                }
            }
        } else {
            val = std::iter::from_fn(|| chars.next_if(|c| *c != ','))
                .collect::<String>()
                .trim()
                .to_owned();
        }
        out.push((key, val));
    }
    out
}

fn md5_hex(s: &str) -> String {
    format!("{:x}", md5::compute(s.as_bytes()))
}

/// The `Authorization` header for one request. `uri`: path and query as sent.
pub fn authorization(
    ch: &Challenge,
    user: &str,
    password: &str,
    method: &str,
    uri: &str,
    nc: u32,
    cnonce: &str,
) -> String {
    let ha1 = md5_hex(&format!("{user}:{}:{password}", ch.realm));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut h = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", algorithm=MD5",
        q(user),
        q(&ch.realm),
        q(&ch.nonce),
        q(uri)
    );
    let response = if ch.qop_auth {
        let nc = format!("{nc:08x}");
        h.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
        md5_hex(&format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", ch.nonce))
    } else {
        md5_hex(&format!("{ha1}:{}:{ha2}", ch.nonce))
    };
    h.push_str(&format!(", response=\"{response}\""));
    if let Some(o) = &ch.opaque {
        h.push_str(&format!(", opaque=\"{}\"", q(o)));
    }
    h
}

/// A request body that can be sent again after a `401`.
pub enum Body {
    Empty,
    Bytes(Vec<u8>),
    /// A file streamed from disk; each sent chunk is added to `progress`.
    File {
        path: PathBuf,
        progress: std::sync::Arc<std::sync::atomic::AtomicU64>,
    },
}

pub fn http_err(e: reqwest::Error) -> AppError {
    AppError::Driver(format!("prusalink http: {e}"))
}

/// PrusaLink's answer to a failed request as an [`AppError`]. Bodies are plain
/// text (`507: Insufficient Storage\n\nFailed to write to location`) or JSON
/// `{"title", "text"}` / `{"message"}`.
pub async fn check(resp: reqwest::Response) -> Result<reqwest::Response, AppError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().await.unwrap_or_default();
    Err(status_error(status.as_u16(), &text))
}

pub fn status_error(status: u16, text: &str) -> AppError {
    let msg = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| {
            ["text", "message", "title"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|m| m.as_str()).map(str::to_owned))
        })
        .unwrap_or_else(|| {
            text.lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty() && !l.starts_with('<'))
                .unwrap_or("")
                .chars()
                .take(200)
                .collect()
        });
    let msg = if msg.is_empty() {
        format!("HTTP {status}")
    } else {
        msg
    };
    match status {
        401 | 403 => AppError::Driver(format!(
            "PrusaLink refused the login ({status}): check the user and password (or API key)"
        )),
        404 => AppError::NotFound(format!("PrusaLink: {msg}")),
        409 => AppError::InvalidInput(format!("PrusaLink: printer busy or file in use: {msg}")),
        507 => AppError::Driver(format!(
            "PrusaLink: the printer's storage is missing or full (507): {msg}"
        )),
        _ => AppError::Driver(format!("prusalink {status}: {msg}")),
    }
}

/// One PrusaLink host: base URL, login, and the current Digest challenge.
pub struct PrusaHttp {
    base: String,
    auth: PrusaAuth,
    http: reqwest::Client,
    /// The last challenge and how many requests used its nonce.
    challenge: Mutex<Option<(Challenge, u32)>>,
}

impl PrusaHttp {
    pub fn new(base_url: &str, auth: PrusaAuth) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            base: base_url.trim().trim_end_matches('/').to_owned(),
            auth,
            http,
            challenge: Mutex::new(None),
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// `<base><path>` with `path` already percent-encoded.
    pub fn url(&self, path: &str) -> Result<reqwest::Url, AppError> {
        reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| AppError::Driver(format!("bad PrusaLink URL: {e}")))
    }

    async fn authorize(
        &self,
        req: reqwest::RequestBuilder,
        method: &reqwest::Method,
        url: &reqwest::Url,
    ) -> reqwest::RequestBuilder {
        match &self.auth {
            PrusaAuth::ApiKey(k) => req.header("X-Api-Key", k),
            PrusaAuth::None => req,
            PrusaAuth::Digest { user, password } => {
                let mut guard = self.challenge.lock().await;
                let Some((ch, nc)) = guard.as_mut() else {
                    return req;
                };
                *nc += 1;
                let uri = match url.query() {
                    Some(q) => format!("{}?{q}", url.path()),
                    None => url.path().to_owned(),
                };
                let cnonce = uuid::Uuid::new_v4().simple().to_string();
                let h = authorization(ch, user, password, method.as_str(), &uri, *nc, &cnonce);
                req.header(reqwest::header::AUTHORIZATION, h)
            }
        }
    }

    async fn build(
        &self,
        method: &reqwest::Method,
        url: &reqwest::Url,
        body: &Body,
        headers: &[(&str, String)],
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, AppError> {
        let mut req = self
            .http
            .request(method.clone(), url.clone())
            .timeout(timeout);
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        req = match body {
            Body::Empty => req,
            Body::Bytes(b) => req
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(b.clone()),
            Body::File { path, progress } => {
                use futures_util::TryStreamExt as _;
                let file = tokio::fs::File::open(path)
                    .await
                    .map_err(|e| AppError::Internal(format!("open {}: {e}", path.display())))?;
                let len = file
                    .metadata()
                    .await
                    .map_err(|e| AppError::Internal(e.to_string()))?
                    .len();
                let progress = progress.clone();
                let stream = tokio_util::io::ReaderStream::with_capacity(file, 256 << 10)
                    .inspect_ok(move |chunk| {
                        progress
                            .fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::Relaxed);
                    });
                req.header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .header(reqwest::header::CONTENT_LENGTH, len)
                    .body(reqwest::Body::wrap_stream(stream))
            }
        };
        Ok(self.authorize(req, method, url).await)
    }

    /// Learn the Digest challenge with a cheap request, so a large body goes out
    /// already authorized.
    async fn prime(&self) {
        if !matches!(self.auth, PrusaAuth::Digest { .. }) || self.challenge.lock().await.is_some() {
            return;
        }
        if let Ok(url) = self.url("/api/version") {
            if let Ok(resp) = self
                .http
                .get(url)
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                self.learn(&resp).await;
            }
        }
    }

    /// Keep the challenge of a `401`; true when there is one to retry with.
    async fn learn(&self, resp: &reqwest::Response) -> bool {
        if resp.status() != reqwest::StatusCode::UNAUTHORIZED {
            return false;
        }
        let ch = resp
            .headers()
            .get_all(reqwest::header::WWW_AUTHENTICATE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(parse_challenge);
        match ch {
            Some(ch) => {
                *self.challenge.lock().await = Some((ch, 0));
                true
            }
            None => false,
        }
    }

    /// Send a request (`path` percent-encoded, from the host root), answering one
    /// Digest challenge. Error statuses are returned as responses, not errors.
    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Body,
        headers: &[(&str, String)],
        timeout: Duration,
    ) -> Result<reqwest::Response, AppError> {
        let url = self.url(path)?;
        if !matches!(body, Body::Empty) {
            self.prime().await;
        }
        let resp = self
            .build(&method, &url, &body, headers, timeout)
            .await?
            .send()
            .await
            .map_err(http_err)?;
        if matches!(self.auth, PrusaAuth::Digest { .. }) && self.learn(&resp).await {
            return self
                .build(&method, &url, &body, headers, timeout)
                .await?
                .send()
                .await
                .map_err(http_err);
        }
        Ok(resp)
    }

    /// GET a JSON document; `None` for `204 No Content`.
    pub async fn get_json(&self, path: &str) -> Result<Option<serde_json::Value>, AppError> {
        let resp = self
            .send(
                reqwest::Method::GET,
                path,
                Body::Empty,
                &[("Accept", "application/json".into())],
                Duration::from_secs(10),
            )
            .await?;
        let resp = check(resp).await?;
        if resp.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let bytes = resp.bytes().await.map_err(http_err)?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| AppError::Driver(format!("prusalink: bad JSON from {path}: {e}")))
    }

    /// A request whose answer carries nothing Foreman needs.
    pub async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Body,
        headers: &[(&str, String)],
        timeout: Duration,
    ) -> Result<(), AppError> {
        check(self.send(method, path, body, headers, timeout).await?).await?;
        Ok(())
    }
}
