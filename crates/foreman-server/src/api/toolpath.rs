//! The G-code view's data: a file read once by `gcode-gpu` into its binary toolpath
//! (one 40-byte record per move, arcs kept whole), which the browser hands to the
//! GPU as it is. Cached under `<data>/cache/toolpath/`, keyed by what the file is
//! (size and modified time), so opening a file again skips the parse.
//!
//! - `GET /api/library/files/{id}/toolpath?plate=N`: `x-plates`/`x-plate` as for `/gcode`
//! - `GET /api/slicing/jobs/{id}/toolpath?plate=N`
//! - `GET /api/printers/{id}/storage/toolpath?path=`

use std::path::{Path as FsPath, PathBuf};
use std::time::UNIX_EPOCH;

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use foreman_core::{
    error::AppError,
    library::{gcode, parse},
    storage::{clean_path, name_of, parent_of},
};
use futures_util::StreamExt;
use serde::Deserialize;
use tracing::{debug, warn};

use super::library::ApiError;
use crate::state::AppState;

type ApiResult<T> = Result<T, ApiError>;

#[derive(Deserialize)]
pub struct PlateQuery {
    plate: Option<u32>,
}

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    path: String,
}

/// `GET /api/library/files/{id}/toolpath?plate=N`
pub async fn library(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<PlateQuery>,
) -> ApiResult<Response> {
    let path = state.library.file_path(id).await?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    let stamp = stamp(&path)?;
    let dir = cache_dir(&state);
    let prefix = format!("lib-{id}-");
    let plate = q.plate;
    let out = tokio::task::spawn_blocking(move || -> Result<Built, AppError> {
        // The plate list comes with the G-code, so a cached plate still needs it:
        // it is kept in the cache's name, `lib-<id>-<plate>-<stamp>-<plates>.ggpu`.
        if let Some(mut hit) = find(&dir, &format!("{prefix}{}-{stamp}-", key(plate))) {
            // The plate sent: the one asked for, else the first.
            hit.plate = plate.or_else(|| hit.plates.split(',').next()?.parse().ok());
            return Ok(hit);
        }
        let read = gcode::load(&path, parse::format_of(&name), plate)?;
        let bytes = gcode_gpu::encode(&gcode_gpu::parse(&read.text));
        let plates = list(&read.plates);
        // One entry per file and plate: drop what an older version of it left.
        let own = format!("{prefix}{}-", key(read.plate.or(plate)));
        store(&dir, &own, &format!("{own}{stamp}-{plates}.ggpu"), &bytes);
        if read.plate != plate {
            // Also under the plate that was asked for (none: the first).
            let asked = format!("{prefix}{}-", key(plate));
            store(
                &dir,
                &asked,
                &format!("{asked}{stamp}-{plates}.ggpu"),
                &bytes,
            );
        }
        Ok(Built {
            bytes,
            plates,
            plate: read.plate,
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("toolpath: {e}")))??;
    Ok(respond(out))
}

/// `GET /api/slicing/jobs/{id}/toolpath?plate=N`
pub async fn slicing_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PlateQuery>,
) -> ApiResult<Response> {
    let plate = q.plate.unwrap_or(1);
    let path = state.slicing.gcode_path(&id, plate).await?;
    let stamp = stamp(&path)?;
    let dir = cache_dir(&state);
    // Job ids are made by Foreman; keep only safe characters in the file name.
    let job: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let prefix = format!("job-{job}-{plate}-");
    let out = tokio::task::spawn_blocking(move || -> Result<Built, AppError> {
        if let Some(hit) = find(&dir, &format!("{prefix}{stamp}-")) {
            return Ok(hit);
        }
        let read = gcode::load(&path, "gcode", None)?;
        let bytes = gcode_gpu::encode(&gcode_gpu::parse(&read.text));
        store(&dir, &prefix, &format!("{prefix}{stamp}-.ggpu"), &bytes);
        Ok(Built {
            bytes,
            plates: String::new(),
            plate: None,
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("toolpath: {e}")))??;
    Ok(respond(out))
}

/// `GET /api/printers/{id}/storage/toolpath?path=`: a file on a printer.
pub async fn printer(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<PathQuery>,
) -> ApiResult<Response> {
    let (_, storage) = state.driver_manager.storage(id).await.ok_or_else(|| {
        ApiError(
            StatusCode::NOT_FOUND,
            format!("printer {id} has no browsable storage (Klipper printers only)"),
        )
    })?;
    let path = clean_path(&q.path)?;
    // What the file is now, from its folder listing; without it, no caching.
    let name = name_of(&path).to_owned();
    let entry = storage
        .list_dir(parent_of(&path))
        .await
        .ok()
        .and_then(|es| es.into_iter().find(|e| e.name == name));
    let dir = cache_dir(&state);
    let prefix = format!("prn-{id}-{:016x}-", fnv(path.as_bytes()));
    let stamp = entry.map(|e| format!("{}-{}", e.size, (e.modified * 1000.0) as u64));
    if let Some(stamp) = &stamp {
        let (dir, want) = (dir.clone(), format!("{prefix}{stamp}-"));
        if let Ok(Some(hit)) = tokio::task::spawn_blocking(move || find(&dir, &want)).await {
            return Ok(respond(hit));
        }
    }
    let (_, mut stream) = storage.read_stream(&path).await?;
    let mut text = Vec::new();
    while let Some(chunk) = stream.next().await {
        text.extend_from_slice(&chunk?);
        if text.len() as u64 > gcode::MAX_BYTES {
            return Err(AppError::InvalidInput(format!(
                "this G-code is over {} MB, too large to draw",
                gcode::MAX_BYTES >> 20
            ))
            .into());
        }
    }
    let out = tokio::task::spawn_blocking(move || {
        let bytes = gcode_gpu::encode(&gcode_gpu::parse(&text));
        if let Some(stamp) = stamp {
            store(&dir, &prefix, &format!("{prefix}{stamp}-.ggpu"), &bytes);
        }
        Built {
            bytes,
            plates: String::new(),
            plate: None,
        }
    })
    .await
    .map_err(|e| AppError::Internal(format!("toolpath: {e}")))?;
    Ok(respond(out))
}

struct Built {
    bytes: Vec<u8>,
    /// Plates of a sliced 3MF, comma-separated (empty otherwise).
    plates: String,
    plate: Option<u32>,
}

fn respond(b: Built) -> Response {
    (
        [
            (
                header::CONTENT_TYPE.as_str(),
                "application/octet-stream".to_owned(),
            ),
            ("x-plates", b.plates),
            (
                "x-plate",
                b.plate.map(|p| p.to_string()).unwrap_or_default(),
            ),
            (header::CACHE_CONTROL.as_str(), "no-store".to_owned()),
        ],
        b.bytes,
    )
        .into_response()
}

fn cache_dir(state: &AppState) -> PathBuf {
    state.data_dir.join("cache").join("toolpath")
}

/// Size and modified time (ms) of a local file: what a cached toolpath was made from.
fn stamp(path: &FsPath) -> Result<String, AppError> {
    let meta = std::fs::metadata(path).map_err(|e| AppError::NotFound(format!("{e}")))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    Ok(format!("{}-{modified}", meta.len()))
}

fn key(plate: Option<u32>) -> String {
    plate.map_or_else(|| "first".to_owned(), |p| p.to_string())
}

fn list(plates: &[u32]) -> String {
    plates
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// A cached toolpath whose name starts with `want`; the plates are the rest of it.
fn find(dir: &FsPath, want: &str) -> Option<Built> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(want) else {
            continue;
        };
        let plates = rest.strip_suffix(".ggpu").unwrap_or_default();
        if !plates.chars().all(|c| c.is_ascii_digit() || c == ',') {
            continue;
        }
        let bytes = std::fs::read(entry.path()).ok()?;
        debug!(file = %name, "toolpath from cache");
        return Some(Built {
            bytes,
            plates: plates.to_owned(),
            plate: None,
        });
    }
    None
}

/// Writes `name`, first removing other entries that start with `own` (older
/// versions of the same file and plate). Failures only cost the cache.
fn store(dir: &FsPath, own: &str, name: &str, bytes: &[u8]) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        warn!("toolpath cache: {e}");
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let n = entry.file_name().to_string_lossy().into_owned();
            if n.starts_with(own) && n != name {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let tmp = dir.join(format!("{name}.part"));
    if std::fs::write(&tmp, bytes).is_ok() {
        if let Err(e) = std::fs::rename(&tmp, dir.join(name)) {
            warn!("toolpath cache: {e}");
        }
    }
}

/// FNV-1a: a short, stable name for a printer path.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trip_keeps_plates_and_replaces_old_versions() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let dir = tmp.path().join("toolpath");
        store(&dir, "lib-7-2-", "lib-7-2-10-100-1,2,3.ggpu", b"old");
        store(&dir, "lib-7-2-", "lib-7-2-11-200-1,2,3.ggpu", b"new");
        assert!(find(&dir, "lib-7-2-10-100-").is_none());
        let hit = find(&dir, "lib-7-2-11-200-").map(|b| (b.bytes, b.plates));
        assert_eq!(hit, Some((b"new".to_vec(), "1,2,3".to_owned())));
        // Another plate of the same file is its own entry.
        store(&dir, "lib-7-3-", "lib-7-3-11-200-1,2,3.ggpu", b"three");
        assert!(find(&dir, "lib-7-2-11-200-").is_some());
    }
}
