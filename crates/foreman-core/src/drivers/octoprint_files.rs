//! OctoPrint file API for the `local` storage, as [`PrinterStorage`].
//!
//! Per docs.octoprint.org (api/files): `GET /api/files/local[/<folder>]`, multipart
//! `POST /api/files/local` (`file`, `path`; or `foldername`, `path` for a folder),
//! `DELETE /api/files/local/<path>`, `POST /api/files/local/<path>`
//! `{command: select|move|copy, …}`, downloads under `/downloads/files/local/<path>`.
//! Every request carries `X-Api-Key`.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt as _;

use crate::{
    error::AppError,
    storage::{
        clean_path, name_of, parent_of, ByteStream, PrinterStorage, RemoteFileMeta, StorageEntry,
    },
};

pub struct OctoPrintFiles {
    base: String,
    api_key: Option<String>,
    http: reqwest::Client,
}

pub(crate) fn http_err(e: reqwest::Error) -> AppError {
    AppError::Driver(format!("octoprint http: {e}"))
}

/// Map an OctoPrint error response to an [`AppError`] (`{"error": "…"}` bodies).
pub(crate) async fn check(resp: reqwest::Response) -> Result<reqwest::Response, AppError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| {
            let t = text.trim();
            if t.is_empty() || t.starts_with('<') {
                status.canonical_reason().unwrap_or("error").to_owned()
            } else {
                t.chars().take(200).collect()
            }
        });
    Err(match status.as_u16() {
        404 => AppError::NotFound(msg),
        400 | 409 | 415 => AppError::InvalidInput(format!("OctoPrint: {msg}")),
        401 | 403 => AppError::Driver(format!("OctoPrint refused the API key ({status}): {msg}")),
        _ => AppError::Driver(format!("octoprint {status}: {msg}")),
    })
}

/// Unix seconds of an OctoPrint file entry (`date`).
fn date_of(v: &Value) -> f64 {
    v.get("date").and_then(Value::as_f64).unwrap_or(0.0)
}

fn meta_of(f: &Value) -> Option<RemoteFileMeta> {
    let a = f.get("gcodeAnalysis")?;
    let est = a.get("estimatedPrintTime").and_then(Value::as_f64);
    let m = RemoteFileMeta {
        estimated_time: est,
        ..Default::default()
    };
    est.is_some().then_some(m)
}

/// One entry of a files listing (`type` folder | machinecode | model).
pub(crate) fn entry_of(v: &Value) -> Option<StorageEntry> {
    let name = v.get("name").and_then(Value::as_str)?;
    if name.starts_with('.') {
        return None;
    }
    let path = v
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| name.to_owned());
    let is_dir = v.get("type").and_then(Value::as_str) == Some("folder");
    Some(StorageEntry {
        name: name.to_owned(),
        path: clean_path(&path).unwrap_or(path),
        is_dir,
        size: v.get("size").and_then(Value::as_u64).unwrap_or(0),
        modified: date_of(v),
        meta: if is_dir { None } else { meta_of(v) },
    })
}

impl OctoPrintFiles {
    pub fn new(base_url: &str, api_key: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(120))
            .build()
            .unwrap_or_default();
        Self {
            base: base_url.trim_end_matches('/').to_owned(),
            api_key,
            http,
        }
    }

    fn req(&self, method: reqwest::Method, url: reqwest::Url) -> reqwest::RequestBuilder {
        let r = self.http.request(method, url);
        match &self.api_key {
            Some(k) if !k.is_empty() => r.header("X-Api-Key", k),
            _ => r,
        }
    }

    /// `<base><prefix>/<segments of path…>`, each segment percent-encoded.
    fn path_url(&self, prefix: &str, path: &str) -> Result<reqwest::Url, AppError> {
        let p = clean_path(path)?;
        let mut url = reqwest::Url::parse(&format!("{}{prefix}", self.base))
            .map_err(|e| AppError::Driver(format!("bad octoprint url: {e}")))?;
        if !p.is_empty() {
            url.path_segments_mut()
                .map_err(|_| AppError::Driver("bad octoprint url".into()))?
                .extend(p.split('/'));
        }
        Ok(url)
    }

    fn file_url(&self, path: &str) -> Result<reqwest::Url, AppError> {
        if clean_path(path)?.is_empty() {
            return Err(AppError::InvalidInput("no file path".into()));
        }
        self.path_url("/api/files/local", path)
    }

    async fn command(&self, path: &str, body: Value) -> Result<(), AppError> {
        let resp = self
            .req(reqwest::Method::POST, self.file_url(path)?)
            .timeout(Duration::from_secs(60))
            .json(&body)
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?;
        Ok(())
    }

    async fn upload_part(
        &self,
        dest: &str,
        part: reqwest::multipart::Part,
    ) -> Result<(), AppError> {
        let dest = clean_path(dest)?;
        let name = name_of(&dest).to_owned();
        if name.is_empty() {
            return Err(AppError::InvalidInput("no file name".into()));
        }
        let mut form = reqwest::multipart::Form::new().part("file", part.file_name(name));
        let folder = parent_of(&dest);
        if !folder.is_empty() {
            form = form.text("path", folder.to_owned());
        }
        let resp = self
            .req(
                reqwest::Method::POST,
                self.path_url("/api/files/local", "")?,
            )
            .multipart(form)
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?;
        Ok(())
    }

    /// Upload an in-memory file (driver trait's `upload_file`).
    pub async fn upload_bytes(&self, dest: &str, data: Vec<u8>) -> Result<(), AppError> {
        self.upload_part(dest, reqwest::multipart::Part::bytes(data))
            .await
    }

    /// Select `path` and start printing it.
    pub async fn select_and_print(&self, path: &str) -> Result<(), AppError> {
        self.command(path, json!({ "command": "select", "print": true }))
            .await
    }
}

#[async_trait]
impl PrinterStorage for OctoPrintFiles {
    async fn list_dir(&self, path: &str) -> Result<Vec<StorageEntry>, AppError> {
        let folder = clean_path(path)?;
        let resp = self
            .req(
                reqwest::Method::GET,
                self.path_url("/api/files/local", &folder)?,
            )
            .timeout(Duration::from_secs(30))
            .query(&[("recursive", "false")])
            .send()
            .await
            .map_err(http_err)?;
        let v: Value = check(resp).await?.json().await.map_err(http_err)?;
        // Root: {files: […]}; a folder: its own entry with {children: […]}.
        let list = v
            .get("files")
            .or_else(|| v.get("children"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out: Vec<StorageEntry> = list.iter().filter_map(entry_of).collect();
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
        let file = tokio::fs::File::open(src)
            .await
            .map_err(|e| AppError::Internal(format!("open {}: {e}", src.display())))?;
        let len = file
            .metadata()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?
            .len();
        let stream =
            tokio_util::io::ReaderStream::with_capacity(file, 256 << 10).inspect_ok(move |chunk| {
                progress.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            });
        let body = reqwest::Body::wrap_stream(stream);
        self.upload_part(
            dest,
            reqwest::multipart::Part::stream_with_length(body, len),
        )
        .await
    }

    async fn download(
        &self,
        path: &str,
        dest: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<u64, AppError> {
        let resp = self
            .req(
                reqwest::Method::GET,
                self.path_url("/downloads/files/local", path)?,
            )
            .send()
            .await
            .map_err(http_err)?;
        let mut resp = check(resp).await?;
        let mut out = tokio::fs::File::create(dest)
            .await
            .map_err(|e| AppError::Internal(format!("create {}: {e}", dest.display())))?;
        let mut n = 0u64;
        while let Some(chunk) = resp.chunk().await.map_err(http_err)? {
            out.write_all(&chunk)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            n += chunk.len() as u64;
            progress.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        out.flush()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(n)
    }

    async fn read_stream(&self, path: &str) -> Result<(Option<u64>, ByteStream), AppError> {
        let resp = self
            .req(
                reqwest::Method::GET,
                self.path_url("/downloads/files/local", path)?,
            )
            .send()
            .await
            .map_err(http_err)?;
        let resp = check(resp).await?;
        let len = resp.content_length();
        let stream = resp
            .bytes_stream()
            .map(|r| r.map(|b| b.to_vec()).map_err(http_err))
            .boxed();
        Ok((len, stream))
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        let resp = self
            .req(reqwest::Method::DELETE, self.file_url(path)?)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?;
        Ok(())
    }

    async fn delete_dir(&self, path: &str) -> Result<(), AppError> {
        if clean_path(path)?.is_empty() {
            return Err(AppError::InvalidInput(
                "refusing to delete the storage root".into(),
            ));
        }
        self.delete_file(path).await
    }

    async fn mkdir(&self, path: &str) -> Result<(), AppError> {
        let p = clean_path(path)?;
        let name = name_of(&p).to_owned();
        if name.is_empty() {
            return Err(AppError::InvalidInput("no folder name".into()));
        }
        let mut form = reqwest::multipart::Form::new().text("foldername", name);
        let parent = parent_of(&p);
        if !parent.is_empty() {
            form = form.text("path", parent.to_owned());
        }
        let resp = self
            .req(
                reqwest::Method::POST,
                self.path_url("/api/files/local", "")?,
            )
            .multipart(form)
            .send()
            .await
            .map_err(http_err)?;
        check(resp).await?;
        Ok(())
    }

    async fn move_entry(&self, from: &str, to: &str) -> Result<(), AppError> {
        self.command(
            from,
            json!({ "command": "move", "destination": clean_path(to)? }),
        )
        .await
    }

    async fn copy_entry(&self, from: &str, to: &str) -> Result<(), AppError> {
        self.command(
            from,
            json!({ "command": "copy", "destination": clean_path(to)? }),
        )
        .await
    }

    async fn active_file(&self) -> Result<Option<String>, AppError> {
        let resp = self
            .req(reqwest::Method::GET, self.path_url("/api/job", "")?)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(http_err)?;
        let v: Value = check(resp).await?.json().await.map_err(http_err)?;
        let state = v.get("state").and_then(Value::as_str).unwrap_or("");
        let running = state.starts_with("Printing")
            || state.starts_with("Paus")
            || state.starts_with("Resuming")
            || state.starts_with("Cancelling")
            || state.starts_with("Finishing");
        let file = v
            .pointer("/job/file/path")
            .and_then(Value::as_str)
            .unwrap_or("");
        Ok((running && !file.is_empty())
            .then(|| clean_path(file).unwrap_or_else(|_| file.to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_entries() {
        let folder = json!({"name": "parts", "path": "parts", "type": "folder", "children": []});
        let file = json!({"name": "cube.gcode", "path": "parts/cube.gcode", "type": "machinecode",
            "size": 1234, "date": 1700000000,
            "gcodeAnalysis": {"estimatedPrintTime": 600.5, "filament": {"tool0": {"length": 812.0}}}});
        let hidden = json!({"name": ".thumbs", "path": ".thumbs", "type": "folder"});
        let d = entry_of(&folder).expect("folder");
        assert!(d.is_dir);
        assert_eq!(d.path, "parts");
        let f = entry_of(&file).expect("file");
        assert!(!f.is_dir);
        assert_eq!(
            (f.path.as_str(), f.size, f.modified),
            ("parts/cube.gcode", 1234, 1.7e9)
        );
        assert_eq!(f.meta.and_then(|m| m.estimated_time), Some(600.5));
        assert!(entry_of(&hidden).is_none());
    }
}
