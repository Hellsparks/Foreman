//! A fake site for adapter tests: answers fixed JSON per path and records what it was
//! asked (query, `Authorization`, hit count). No live calls in tests.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::IntoResponse,
};
use serde_json::Value;

#[derive(Default)]
struct Seen {
    hits: HashMap<String, usize>,
    query: HashMap<String, String>,
    auth: HashMap<String, String>,
    body: HashMap<String, String>,
}

type Routes = Arc<HashMap<String, (u16, Vec<u8>, &'static str)>>;

pub struct FakeSite {
    pub base: String,
    seen: Arc<Mutex<Seen>>,
}

async fn answer(
    State((routes, seen)): State<(Routes, Arc<Mutex<Seen>>)>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let path = uri.path().to_owned();
    {
        let mut s = seen.lock().unwrap_or_else(|p| p.into_inner());
        *s.hits.entry(path.clone()).or_default() += 1;
        s.query
            .insert(path.clone(), uri.query().unwrap_or_default().to_owned());
        if let Some(a) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
            s.auth.insert(path.clone(), a.to_owned());
        }
        s.body
            .insert(path.clone(), String::from_utf8_lossy(&body).into_owned());
    }
    // `path#needle` routes match a POST whose body contains the needle (GraphQL).
    let text = String::from_utf8_lossy(&body);
    let by_body = routes.iter().find_map(|(k, v)| {
        let (p, needle) = k.split_once('#')?;
        (p == path && text.contains(needle)).then_some(v)
    });
    match by_body.or_else(|| routes.get(&path)) {
        Some((status, bytes, ctype)) => (
            StatusCode::from_u16(*status).unwrap_or(StatusCode::OK),
            [("content-type", *ctype)],
            bytes.clone(),
        ),
        None => (
            StatusCode::NOT_FOUND,
            [("content-type", "text/plain")],
            b"no route".to_vec(),
        ),
    }
}

impl FakeSite {
    pub async fn start(routes: &[(&str, Value)]) -> Self {
        let r: Vec<(&str, u16, Value)> = routes.iter().map(|(p, v)| (*p, 200, v.clone())).collect();
        Self::start_with_status(&r).await
    }

    pub async fn start_with_status(routes: &[(&str, u16, Value)]) -> Self {
        let map: HashMap<String, (u16, Vec<u8>, &'static str)> = routes
            .iter()
            .map(|(p, s, v)| {
                (
                    (*p).to_owned(),
                    (*s, v.to_string().into_bytes(), "application/json"),
                )
            })
            .collect();
        Self::serve(map).await
    }

    /// Raw bytes per path (files, images).
    pub async fn start_raw(routes: &[(&str, u16, Vec<u8>, &'static str)]) -> Self {
        let map = routes
            .iter()
            .map(|(p, s, b, c)| ((*p).to_owned(), (*s, b.clone(), *c)))
            .collect();
        Self::serve(map).await
    }

    async fn serve(map: HashMap<String, (u16, Vec<u8>, &'static str)>) -> Self {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let app = axum::Router::new()
            .fallback(answer)
            .with_state((Arc::new(map), Arc::clone(&seen)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake site");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            base: format!("http://{addr}"),
            seen,
        }
    }

    fn with<T>(&self, f: impl FnOnce(&Seen) -> T) -> T {
        f(&self.seen.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn hits(&self, path: &str) -> usize {
        self.with(|s| s.hits.get(path).copied().unwrap_or(0))
    }

    pub fn last_query(&self, path: &str) -> String {
        self.with(|s| s.query.get(path).cloned().unwrap_or_default())
    }

    pub fn last_auth(&self, path: &str) -> Option<String> {
        self.with(|s| s.auth.get(path).cloned())
    }

    pub fn last_body(&self, path: &str) -> String {
        self.with(|s| s.body.get(path).cloned().unwrap_or_default())
    }
}
