//! Saved skins: theme files (tokens, fonts, per-mode colours) with their own custom CSS,
//! kept on the server so every browser and the desktop app share one list.
//!
//! - `GET    /api/themes`       → every saved skin, sorted by name
//! - `POST   /api/themes`       → save a new one (201 with its id)
//! - `PUT    /api/themes/{id}`  → replace one
//! - `DELETE /api/themes/{id}`  → remove one
//!
//! Each skin is `<data_dir>/themes/<id>.json` (a folder the backup already carries).
//! The server checks the shape and the CSS; token values are checked by the browser
//! (`frontend/src/theme/userTheme.ts`), which applies nothing it can't parse. Which skin a
//! browser uses stays in that browser, like the colour scheme.

use std::path::{Path as FsPath, PathBuf};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tracing::warn;
use ts_rs::TS;

use crate::{api::auth::forbid_api_key, auth::AuthCtx, state::AppState};

/// Largest request body: a theme plus up to 1 MB of CSS.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// Largest custom CSS in one skin (same cap as the data-folder custom.css).
pub const MAX_CSS_BYTES: usize = 1024 * 1024;
/// Most skins kept; past this, delete one first.
pub const MAX_SKINS: usize = 200;

const TOP_KEYS: &[&str] = &[
    "name",
    "description",
    "tokens",
    "fonts",
    "modes",
    "light",
    "dark",
    "css",
];

/// One saved skin. `theme` is the theme file as uploaded (see userTheme.ts for its keys).
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SavedSkin {
    pub id: String,
    #[ts(type = "Record<string, unknown>")]
    pub theme: Value,
}

/// A skin id: lowercase letters, digits and dashes, as made by [`slug`].
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The id a name gets: "Orca-style (dark)" → "orca-style-dark".
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "skin".into()
    } else {
        out
    }
}

/// Custom CSS may not load anything from another host: no `@import`, and no `url()` that
/// starts with a scheme or `//`. Local `url(/theme/fonts/…)` and data URLs are fine.
pub fn check_css(css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err("css is larger than 1 MB".into());
    }
    let lower = css.to_ascii_lowercase();
    if lower.contains("@import") {
        return Err("css may not use @import".into());
    }
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("url(") {
        let arg = rest[i + 4..]
            .trim_start()
            .trim_start_matches(['"', '\''])
            .trim_start();
        let remote = arg.starts_with("//")
            || arg.split_once(':').is_some_and(|(scheme, _)| {
                !scheme.is_empty()
                    && scheme != "data"
                    && scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            });
        if remote {
            return Err(
                "css may not load files from other hosts (url() with http:, https: or //)".into(),
            );
        }
        rest = &rest[i + 4..];
    }
    Ok(())
}

/// The shape of a theme file. Token values are the browser's to check.
pub fn validate(theme: &Value) -> Result<(), String> {
    let Some(obj) = theme.as_object() else {
        return Err("a theme file is a JSON object".into());
    };
    if let Some(k) = obj.keys().find(|k| !TOP_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "unknown key \"{k}\" (allowed: {})",
            TOP_KEYS.join(", ")
        ));
    }
    match obj.get("name").and_then(Value::as_str).map(str::trim) {
        Some(n) if !n.is_empty() && n.chars().count() <= 80 => {}
        _ => return Err("\"name\" must be a non-empty string of at most 80 characters".into()),
    }
    if let Some(d) = obj.get("description") {
        if !d.as_str().is_some_and(|d| d.chars().count() <= 500) {
            return Err("\"description\" must be a string of at most 500 characters".into());
        }
    }
    if !obj.get("tokens").is_some_and(Value::is_object) {
        return Err("\"tokens\" must be an object of token → value".into());
    }
    for k in ["light", "dark"] {
        if obj.get(k).is_some_and(|v| !v.is_object()) {
            return Err(format!("\"{k}\" must be an object of token → value"));
        }
    }
    for k in ["fonts", "modes"] {
        if obj.get(k).is_some_and(|v| !v.is_array()) {
            return Err(format!("\"{k}\" must be a list"));
        }
    }
    if let Some(css) = obj.get("css") {
        let Some(css) = css.as_str() else {
            return Err("\"css\" must be a string".into());
        };
        check_css(css)?;
    }
    Ok(())
}

fn dir(state: &AppState) -> PathBuf {
    state.data_dir.join("themes")
}

fn file(state: &AppState, id: &str) -> PathBuf {
    dir(state).join(format!("{id}.json"))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn read_skin(path: &FsPath) -> Option<Value> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_file() || meta.len() > BODY_LIMIT as u64 {
        return None;
    }
    let bytes = tokio::fs::read(path).await.ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    validate(&v).ok().map(|_| v)
}

async fn list_skins(state: &AppState) -> Vec<SavedSkin> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir(state)).await else {
        return out;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json").filter(|id| valid_id(id)) else {
            continue;
        };
        match read_skin(&entry.path()).await {
            Some(theme) => out.push(SavedSkin {
                id: id.to_string(),
                theme,
            }),
            None => warn!("themes: skipping {name}: not a valid theme file"),
        }
    }
    let key = |s: &SavedSkin| s.theme["name"].as_str().unwrap_or_default().to_lowercase();
    out.sort_by_key(key);
    out
}

/// Write via a temp file and a rename, so a reader never sees half a skin.
async fn write_skin(state: &AppState, id: &str, theme: &Value) -> Result<(), String> {
    let d = dir(state);
    tokio::fs::create_dir_all(&d)
        .await
        .map_err(|e| e.to_string())?;
    let body = serde_json::to_vec_pretty(theme).map_err(|e| e.to_string())?;
    let tmp = d.join(format!(".{id}.json.tmp"));
    tokio::fs::write(&tmp, body)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, file(state, id))
        .await
        .map_err(|e| e.to_string())
}

/// Keep only the known keys, with the name trimmed.
fn clean(theme: Value) -> Value {
    let Value::Object(obj) = theme else {
        return theme;
    };
    let mut out = Map::new();
    for (k, v) in obj {
        if TOP_KEYS.contains(&k.as_str()) {
            let v = match (k.as_str(), v) {
                ("name", Value::String(s)) => Value::String(s.trim().to_string()),
                ("css", Value::String(s)) if s.trim().is_empty() => continue,
                (_, v) => v,
            };
            out.insert(k, v);
        }
    }
    Value::Object(out)
}

/// `GET /api/themes`
pub async fn list(State(state): State<AppState>) -> Json<Vec<SavedSkin>> {
    Json(list_skins(&state).await)
}

/// `POST /api/themes`
pub async fn create(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(theme): Json<Value>,
) -> Response {
    if let Some(r) = forbid_api_key(&ctx) {
        return r;
    }
    if let Err(e) = validate(&theme) {
        return err(StatusCode::BAD_REQUEST, e);
    }
    let theme = clean(theme);
    let existing = list_skins(&state).await;
    if existing.len() >= MAX_SKINS {
        return err(
            StatusCode::CONFLICT,
            format!("at most {MAX_SKINS} skins: delete one first"),
        );
    }
    let base = slug(theme["name"].as_str().unwrap_or_default());
    let mut id = base.clone();
    let mut n = 2;
    while tokio::fs::try_exists(file(&state, &id))
        .await
        .unwrap_or(false)
    {
        id = format!("{base}-{n}");
        n += 1;
    }
    match write_skin(&state, &id, &theme).await {
        Ok(()) => (StatusCode::CREATED, Json(SavedSkin { id, theme })).into_response(),
        Err(e) => {
            warn!("themes: save failed: {e}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "could not save the skin")
        }
    }
}

/// `PUT /api/themes/{id}`
pub async fn replace(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<String>,
    Json(theme): Json<Value>,
) -> Response {
    if let Some(r) = forbid_api_key(&ctx) {
        return r;
    }
    if !valid_id(&id)
        || !tokio::fs::try_exists(file(&state, &id))
            .await
            .unwrap_or(false)
    {
        return err(StatusCode::NOT_FOUND, "no such skin");
    }
    if let Err(e) = validate(&theme) {
        return err(StatusCode::BAD_REQUEST, e);
    }
    let theme = clean(theme);
    match write_skin(&state, &id, &theme).await {
        Ok(()) => Json(SavedSkin { id, theme }).into_response(),
        Err(e) => {
            warn!("themes: save failed: {e}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "could not save the skin")
        }
    }
}

/// `DELETE /api/themes/{id}`
pub async fn remove(
    State(state): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = forbid_api_key(&ctx) {
        return r;
    }
    if !valid_id(&id) {
        return err(StatusCode::NOT_FOUND, "no such skin");
    }
    match tokio::fs::remove_file(file(&state, &id)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            err(StatusCode::NOT_FOUND, "no such skin")
        }
        Err(e) => {
            warn!("themes: delete failed: {e}");
            err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not delete the skin",
            )
        }
    }
}
