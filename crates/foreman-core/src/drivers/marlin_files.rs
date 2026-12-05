//! A Marlin printer's storage for Send and the Library.
//!
//! - **Stream mode**: "uploading to print" stages the file in Foreman's memory and
//!   returns a [`STREAM_PREFIX`] path; `start_print` streams it line by line.
//! - **SD card** (when the firmware has one and a card is in): `M20` lists it, `M28`
//!   … `M29` writes a file line by line (slow over a serial link: seconds per
//!   kilobyte), `M30` deletes. Marlin stores files under DOS 8.3 names; uploads get
//!   one made from the file name ([`dos_name`]). Folders and downloads aren't
//!   possible over G-code.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use async_trait::async_trait;
use tracing::info;

use super::{
    marlin::{Shared, MAX_STREAM_BYTES, STREAM_PREFIX},
    marlin_proto::{clean_line, dos_name, parse_file_list, parse_sd, SdReport},
};
use crate::{
    domain::MarlinPrintMode,
    error::AppError,
    storage::{ByteStream, PrinterStorage, StorageEntry},
};

/// Files staged for streaming kept at once (each Send stages one; starting it
/// takes it out).
const MAX_STAGED: usize = 4;

pub struct MarlinFiles {
    shared: Arc<Shared>,
}

impl MarlinFiles {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    fn sd_capable(&self) -> bool {
        self.shared.firmware().cap("SDCARD")
    }

    /// Stage a file for streaming; the path to start it with.
    async fn stage(&self, dest: &str, data: Vec<u8>) -> Result<String, AppError> {
        if data.len() > MAX_STREAM_BYTES {
            return Err(AppError::InvalidInput(format!(
                "{dest} is larger than {} MB, too large to stream",
                MAX_STREAM_BYTES / (1024 * 1024)
            )));
        }
        let name = dest.trim_start_matches('/').to_owned();
        let mut staged = self.shared.staged.lock().await;
        if staged.len() >= MAX_STAGED && !staged.contains_key(&name) {
            // Drop the oldest-looking entry: staging is only a hand-over to start_print.
            if let Some(k) = staged.keys().next().cloned() {
                staged.remove(&k);
            }
        }
        staged.insert(name.clone(), Arc::new(data));
        Ok(format!("{STREAM_PREFIX}{name}"))
    }

    /// Write a file to the SD card with `M28` … `M29`; returns its 8.3 path.
    async fn sd_write(
        &self,
        dest: &str,
        data: &[u8],
        progress: Option<Arc<AtomicU64>>,
    ) -> Result<String, AppError> {
        if !self.sd_capable() {
            return Err(AppError::NotImplemented(
                "this printer has no SD card support".into(),
            ));
        }
        if self.shared.state().media == Some(false) {
            return Err(AppError::InvalidInput("no SD card in the printer".into()));
        }
        if self.shared.state().running {
            return Err(AppError::InvalidInput(
                "the printer is printing; SD uploads wait until it is done".into(),
            ));
        }
        let short = dos_name(dest);
        let link = self.shared.link().await?;
        let open = link.cmd(&format!("M28 {short}")).await?;
        if open
            .iter()
            .any(|l| matches!(parse_sd(l), Some(SdReport::OpenFailed(_))))
        {
            return Err(AppError::Driver(format!("SD card: can't create {short}")));
        }
        let text = String::from_utf8_lossy(data);
        let mut sent = 0u64;
        let mut result = Ok(());
        for raw in text.lines() {
            sent += raw.len() as u64 + 1;
            if let Some(line) = clean_line(raw) {
                if let Err(e) = link.cmd(&line).await {
                    result = Err(e);
                    break;
                }
            }
            if let Some(p) = &progress {
                p.store(sent, Ordering::Relaxed);
            }
        }
        // Close the file even after an error, so the card isn't left writing.
        let closed = link.cmd("M29").await;
        result?;
        closed?;
        info!(
            printer_id = self.shared.config.printer_id,
            file = %short,
            bytes = data.len(),
            "marlin: written to SD"
        );
        Ok(format!("/{short}"))
    }

    pub async fn upload_bytes(&self, dest: &str, data: Vec<u8>) -> Result<(), AppError> {
        self.sd_write(dest, &data, None).await.map(|_| ())
    }
}

#[async_trait]
impl PrinterStorage for MarlinFiles {
    async fn list_dir(&self, path: &str) -> Result<Vec<StorageEntry>, AppError> {
        if !self.sd_capable() || self.shared.state().media == Some(false) {
            return Ok(Vec::new());
        }
        let link = self.shared.link().await?;
        let long = self.shared.firmware().cap("LONG_FILENAME");
        let lines = link.cmd(if long { "M20 L" } else { "M20" }).await?;
        let folder = path.trim_matches('/').to_ascii_uppercase();
        Ok(parse_file_list(lines.iter().map(String::as_str))
            .into_iter()
            .filter(|f| {
                let p = f.short.trim_start_matches('/');
                let parent = p.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
                parent.eq_ignore_ascii_case(&folder)
            })
            .map(|f| StorageEntry {
                name: f.name,
                path: f.short.trim_start_matches('/').to_owned(),
                is_dir: false,
                size: f.size.unwrap_or(0),
                modified: 0.0,
                meta: None,
            })
            .collect())
    }

    async fn upload(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<(), AppError> {
        let data = tokio::fs::read(src)
            .await
            .map_err(|e| AppError::Internal(format!("read {}: {e}", src.display())))?;
        self.sd_write(dest, &data, Some(progress)).await.map(|_| ())
    }

    /// Stream mode: staged in memory. SD mode: written to the card (slow).
    async fn upload_to_print(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<String, AppError> {
        let data = tokio::fs::read(src)
            .await
            .map_err(|e| AppError::Internal(format!("read {}: {e}", src.display())))?;
        match self.shared.config.settings.print_mode {
            MarlinPrintMode::Stream => {
                progress.store(data.len() as u64, Ordering::Relaxed);
                self.stage(dest, data).await
            }
            MarlinPrintMode::Sd => self.sd_write(dest, &data, Some(progress)).await,
        }
    }

    async fn download(
        &self,
        _path: &str,
        _dest: &Path,
        _progress: Arc<AtomicU64>,
    ) -> Result<u64, AppError> {
        Err(AppError::NotImplemented(
            "files can't be read back from a Marlin SD card over G-code".into(),
        ))
    }

    async fn read_stream(&self, _path: &str) -> Result<(Option<u64>, ByteStream), AppError> {
        Err(AppError::NotImplemented(
            "files can't be read back from a Marlin SD card over G-code".into(),
        ))
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        if self.shared.state().running {
            return Err(AppError::InvalidInput(
                "the printer is printing; delete files when it is done".into(),
            ));
        }
        let link = self.shared.link().await?;
        link.cmd(&format!("M30 /{}", path.trim_start_matches('/')))
            .await
            .map(|_| ())
    }

    async fn delete_dir(&self, _path: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "Marlin can't delete SD folders over G-code".into(),
        ))
    }

    async fn mkdir(&self, _path: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "Marlin can't make SD folders over G-code".into(),
        ))
    }

    async fn move_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "Marlin can't rename SD files over G-code".into(),
        ))
    }

    async fn copy_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "Marlin can't copy SD files over G-code".into(),
        ))
    }

    async fn active_file(&self) -> Result<Option<String>, AppError> {
        let s = self.shared.state();
        Ok(s.filename.filter(|_| s.running))
    }
}
