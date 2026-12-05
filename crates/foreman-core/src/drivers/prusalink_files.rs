//! PrusaLink's file API for the printer's USB drive, as [`PrinterStorage`].
//!
//! PrusaLink v1 (Prusa-Link-Web `spec/openapi.yaml`): `GET /api/v1/files/usb/<path>`
//! (a folder lists `children`), `PUT` uploads (`Overwrite: ?1`), `POST` starts a
//! print, `DELETE` removes. Contents download from the entry's `refs.download`.
//! Entries have an 8.3 `name` (`FOREMA~1.GCO`) and a long `display_name`; Foreman
//! shows and lists by the long one, which the firmware accepts in paths, but starts a
//! print by the path the printer answers the upload with ([`stored_path`]), never the
//! name it sent. There is no move or copy.

use std::{
    path::Path,
    sync::{atomic::AtomicU64, Arc},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::io::AsyncWriteExt as _;

use crate::{
    drivers::prusalink_http::{check, http_err, Body, PrusaHttp},
    error::AppError,
    storage::{clean_path, ByteStream, PrinterStorage, RemoteFileMeta, StorageEntry},
};

/// The printer's writable storage (Prusa firmware: the USB drive).
pub const STORAGE: &str = "usb";

pub struct PrusaLinkFiles {
    http: Arc<PrusaHttp>,
}

/// `/api/v1/files/usb/<segments…>`, each segment percent-encoded; a trailing
/// `/` for a folder.
pub fn files_path(path: &str, folder: bool) -> Result<String, AppError> {
    let p = clean_path(path)?;
    let mut url = reqwest::Url::parse("http://x/api/v1/files")
        .map_err(|e| AppError::Internal(e.to_string()))?;
    {
        let mut seg = url
            .path_segments_mut()
            .map_err(|_| AppError::Internal("bad URL".into()))?;
        seg.push(STORAGE);
        if !p.is_empty() {
            seg.extend(p.split('/'));
        }
        if folder {
            seg.push("");
        }
    }
    Ok(url.path().to_owned())
}

/// A path the printer reports (`/usb/a/b.gcode`) → relative to the storage root.
pub fn storage_relative(path: &str) -> String {
    let t = path.trim().trim_start_matches('/');
    let t = t
        .strip_prefix(STORAGE)
        .filter(|r| r.is_empty() || r.starts_with('/'))
        .unwrap_or(t);
    clean_path(t).unwrap_or_else(|_| t.trim_matches('/').to_owned())
}

fn meta_of(v: &Value) -> Option<RemoteFileMeta> {
    let m = v.get("meta")?;
    let est = m
        .get("estimated_print_time")
        .or_else(|| m.get("print_time"))
        .and_then(Value::as_f64);
    let meta = RemoteFileMeta {
        estimated_time: est,
        filament_type: m
            .get("filament_type")
            .and_then(Value::as_str)
            .map(str::to_owned),
        nozzle_diameter: m.get("nozzle_diameter").and_then(Value::as_f64),
        layer_height: m.get("layer_height").and_then(Value::as_f64),
        ..Default::default()
    };
    (meta.estimated_time.is_some() || meta.filament_type.is_some()).then_some(meta)
}

/// Where the printer stored a file, relative to the storage root, from its entry:
/// `refs.download` (`/usb/FOLDER~1/FOREMA~1.GCO`), else the 8.3 `name` in `dest`'s
/// folder. None when the entry names neither.
pub fn stored_path(dest: &str, entry: &Value) -> Option<String> {
    if let Some(dl) = entry.pointer("/refs/download").and_then(Value::as_str) {
        let rel = storage_relative(dl);
        if !rel.is_empty() {
            return Some(rel);
        }
    }
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.contains('/'))?;
    let folder = clean_path(crate::storage::parent_of(dest)).ok()?;
    Some(crate::storage::join(&folder, name))
}

/// One entry of a folder's `children` (`type` FOLDER | PRINT_FILE | FILE | FIRMWARE).
pub fn entry_of(folder: &str, v: &Value) -> Option<StorageEntry> {
    let name = v
        .get("display_name")
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())?;
    if name.starts_with('.') {
        return None;
    }
    let is_dir = v
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("folder"));
    let path = crate::storage::join(folder, name);
    Some(StorageEntry {
        name: name.to_owned(),
        path,
        is_dir,
        size: v.get("size").and_then(Value::as_u64).unwrap_or(0),
        modified: v.get("m_timestamp").and_then(Value::as_f64).unwrap_or(0.0),
        meta: if is_dir { None } else { meta_of(v) },
    })
}

impl PrusaLinkFiles {
    pub fn new(http: Arc<PrusaHttp>) -> Self {
        Self { http }
    }

    /// Upload bytes (driver trait's `upload_file`), replacing a file of that name.
    pub async fn upload_bytes(&self, dest: &str, data: Vec<u8>) -> Result<(), AppError> {
        self.put(dest, Body::Bytes(data)).await
    }

    async fn put(&self, dest: &str, body: Body) -> Result<(), AppError> {
        self.put_entry(dest, body).await.map(|_| ())
    }

    /// Upload; the stored entry the printer answers with (`201` + JSON), if any.
    async fn put_entry(&self, dest: &str, body: Body) -> Result<Option<Value>, AppError> {
        if clean_path(dest)?.is_empty() {
            return Err(AppError::InvalidInput("no file name".into()));
        }
        let resp = self
            .http
            .send(
                reqwest::Method::PUT,
                &files_path(dest, false)?,
                body,
                &[
                    ("Overwrite", "?1".into()),
                    ("Print-After-Upload", "?0".into()),
                ],
                Duration::from_secs(600),
            )
            .await?;
        let bytes = check(resp).await?.bytes().await.map_err(http_err)?;
        Ok(serde_json::from_slice(&bytes).ok())
    }

    /// The path to print an uploaded file by: the printer's own (8.3) path from its
    /// answer to the upload, else from looking the file up by the name sent.
    async fn printer_path(&self, dest: &str, uploaded: Option<Value>) -> Result<String, AppError> {
        if let Some(p) = uploaded.as_ref().and_then(|v| stored_path(dest, v)) {
            return Ok(p);
        }
        let v = self
            .http
            .get_json(&files_path(dest, false)?)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("PrusaLink: {dest} not on the printer")))?;
        stored_path(dest, &v).ok_or_else(|| {
            AppError::Driver(format!("PrusaLink doesn't say where {dest} was stored"))
        })
    }

    /// Start printing `path` (`POST`; 409 when a print is running).
    pub async fn print(&self, path: &str) -> Result<(), AppError> {
        self.http
            .call(
                reqwest::Method::POST,
                &files_path(path, false)?,
                Body::Empty,
                &[],
                Duration::from_secs(30),
            )
            .await
    }

    /// The entry's download address (`refs.download`, from the host root).
    async fn download_path(&self, path: &str) -> Result<String, AppError> {
        let v = self
            .http
            .get_json(&files_path(path, false)?)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("PrusaLink: {path}")))?;
        v.pointer("/refs/download")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| AppError::Driver(format!("PrusaLink gives no download for {path}")))
    }

    async fn open(&self, path: &str) -> Result<reqwest::Response, AppError> {
        let dl = self.download_path(path).await?;
        let resp = self
            .http
            .send(
                reqwest::Method::GET,
                &dl,
                Body::Empty,
                &[],
                Duration::from_secs(600),
            )
            .await?;
        check(resp).await
    }

    async fn delete(&self, path: &str, folder: bool) -> Result<(), AppError> {
        self.http
            .call(
                reqwest::Method::DELETE,
                &files_path(path, folder)?,
                Body::Empty,
                &[],
                Duration::from_secs(30),
            )
            .await
    }
}

#[async_trait]
impl PrinterStorage for PrusaLinkFiles {
    async fn list_dir(&self, path: &str) -> Result<Vec<StorageEntry>, AppError> {
        let folder = clean_path(path)?;
        let v = self
            .http
            .get_json(&files_path(&folder, true)?)
            .await?
            .unwrap_or(Value::Null);
        let mut out: Vec<StorageEntry> = v
            .get("children")
            .and_then(Value::as_array)
            .map(|c| c.iter().filter_map(|e| entry_of(&folder, e)).collect())
            .unwrap_or_default();
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    async fn upload(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<(), AppError> {
        self.put(
            dest,
            Body::File {
                path: src.to_path_buf(),
                progress,
            },
        )
        .await
    }

    async fn upload_to_print(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<String, AppError> {
        let entry = self
            .put_entry(
                dest,
                Body::File {
                    path: src.to_path_buf(),
                    progress,
                },
            )
            .await?;
        self.printer_path(dest, entry).await
    }

    async fn download(
        &self,
        path: &str,
        dest: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<u64, AppError> {
        let mut resp = self.open(path).await?;
        let mut out = tokio::fs::File::create(dest)
            .await
            .map_err(|e| AppError::Internal(format!("create {}: {e}", dest.display())))?;
        let mut n = 0u64;
        while let Some(chunk) = resp.chunk().await.map_err(http_err)? {
            out.write_all(&chunk)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            n += chunk.len() as u64;
            progress.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::Relaxed);
        }
        out.flush()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(n)
    }

    async fn read_stream(&self, path: &str) -> Result<(Option<u64>, ByteStream), AppError> {
        let resp = self.open(path).await?;
        let len = resp.content_length();
        let stream = resp
            .bytes_stream()
            .map(|r| r.map(|b| b.to_vec()).map_err(http_err))
            .boxed();
        Ok((len, stream))
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        if clean_path(path)?.is_empty() {
            return Err(AppError::InvalidInput("no file path".into()));
        }
        self.delete(path, false).await
    }

    async fn delete_dir(&self, path: &str) -> Result<(), AppError> {
        if clean_path(path)?.is_empty() {
            return Err(AppError::InvalidInput(
                "refusing to delete the storage root".into(),
            ));
        }
        self.delete(path, true).await
    }

    async fn mkdir(&self, path: &str) -> Result<(), AppError> {
        if clean_path(path)?.is_empty() {
            return Err(AppError::InvalidInput("no folder name".into()));
        }
        self.http
            .call(
                reqwest::Method::PUT,
                &files_path(path, true)?,
                Body::Empty,
                &[],
                Duration::from_secs(30),
            )
            .await
    }

    async fn move_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "PrusaLink can't move or rename files".into(),
        ))
    }

    async fn copy_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "PrusaLink can't copy files".into(),
        ))
    }

    async fn active_file(&self) -> Result<Option<String>, AppError> {
        let Some(v) = self.http.get_json("/api/v1/job").await? else {
            return Ok(None);
        };
        let running = matches!(
            v.get("state").and_then(Value::as_str),
            Some("PRINTING" | "PAUSED")
        );
        Ok(running
            .then(|| crate::drivers::prusalink::job_file(&v))
            .flatten())
    }
}
