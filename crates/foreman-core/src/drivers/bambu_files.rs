//! A Bambu printer's SD card over implicit FTPS (port 990), as [`PrinterStorage`].
//!
//! Foreman writes and deletes only inside `/foreman/` on the card: anything else on
//! it (the owner's files, the OTA zip, logs) is read-only here. Every send gets its
//! own unique name, so nothing is ever overwritten.

use std::{
    io::Read,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use async_trait::async_trait;
use futures_util::stream;
use tracing::info;

use super::bambu::ftps_connect_sync;
use crate::{
    error::AppError,
    storage::{clean_path, ByteStream, PrinterStorage, StorageEntry},
};

/// The only folder on the SD card Foreman writes to.
pub const FOREMAN_DIR: &str = "foreman";

pub struct BambuStorage {
    host: String,
    access_code: String,
}

impl BambuStorage {
    pub fn new(host: String, access_code: String) -> Self {
        Self { host, access_code }
    }
}

/// `path` cleaned, and refused unless it is inside `foreman/` (the folder itself
/// is not a file to write or delete).
pub fn foreman_path(path: &str) -> Result<String, AppError> {
    let p = clean_path(path)?;
    match p.strip_prefix(FOREMAN_DIR) {
        Some(rest) if rest.starts_with('/') && rest.len() > 1 => Ok(p),
        _ => Err(AppError::InvalidInput(format!(
            "Foreman only writes inside /{FOREMAN_DIR}/ on the printer's SD card, not {path:?}"
        ))),
    }
}

/// The name a file gets on the card: its own name made safe for the printer (ASCII
/// letters, digits, `-`, `_`, `.`, `(`, `)`; spaces become `_`; at most 60 characters)
/// as a `.gcode.3mf`: "Swatch SIM test spool PLA" → `Swatch_SIM_test_spool_PLA.gcode.3mf`.
pub fn card_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let stem = [".gcode.3mf", ".3mf", ".gcode"]
        .iter()
        .find(|e| lower.ends_with(*e))
        .map_or(name, |e| &name[..name.len() - e.len()]);
    let mut safe = String::new();
    for c in stem.trim().chars() {
        let c = match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | '(' | ')' => c,
            _ => '_',
        };
        if !(c == '_' && safe.ends_with('_')) {
            safe.push(c);
        }
    }
    let safe: String = safe.trim_matches('_').chars().take(60).collect();
    let safe = if safe.is_empty() {
        "foreman".to_owned()
    } else {
        safe
    };
    format!("{safe}.gcode.3mf")
}

/// `card_name` with the first 6 hex of the file's MD5 added, for when another file
/// already has that name: `Swatch_SIM_test_spool_PLA-af3eeb.gcode.3mf`.
pub fn card_name_tagged(name: &str, md5: &str) -> String {
    let base = card_name(name);
    let stem = &base[..base.len() - ".gcode.3mf".len()];
    let tag: String = md5.chars().take(6).collect::<String>().to_lowercase();
    format!("{stem}-{tag}.gcode.3mf")
}

/// MD5 of a local file, lowercase hex, read in chunks.
pub async fn file_md5(path: &Path) -> Result<String, AppError> {
    let path = path.to_owned();
    blocking(move || {
        let mut f = std::fs::File::open(&path)
            .map_err(|e| AppError::Internal(format!("open {}: {e}", path.display())))?;
        let mut ctx = md5::Context::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = f
                .read(&mut buf)
                .map_err(|e| AppError::Internal(format!("read {}: {e}", path.display())))?;
            if n == 0 {
                break;
            }
            ctx.consume(&buf[..n]);
        }
        Ok(format!("{:x}", ctx.finalize()))
    })
    .await
}

/// A reader that counts the bytes it hands out.
struct Counting<R> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Driver(format!("ftps task: {e}")))?
}

#[async_trait]
impl PrinterStorage for BambuStorage {
    async fn list_dir(&self, path: &str) -> Result<Vec<StorageEntry>, AppError> {
        let dir = clean_path(path)?;
        let (host, code) = (self.host.clone(), self.access_code.clone());
        blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &code)?;
            let target = format!("/{dir}");
            let lines = ftp
                .list(Some(&target))
                .map_err(|e| (e.to_string(), target.clone()));
            let _ = ftp.quit();
            // /foreman/ does not exist before the first send: the card answers 550.
            // That is an empty folder, not an error.
            let lines = match lines {
                Err((msg, t)) if t == format!("/{FOREMAN_DIR}") && msg.contains("550") => {
                    return Ok(Vec::new());
                }
                Err((msg, t)) => {
                    return Err(AppError::Driver(format!("ftps list {t}: {msg}")));
                }
                Ok(l) => Ok(l),
            };
            let lines: Result<Vec<String>, AppError> = lines;
            let mut out = Vec::new();
            for line in lines? {
                let Ok(f) = suppaftp::list::File::try_from(line.as_str()) else {
                    continue;
                };
                let name = f.name().to_owned();
                if name.starts_with('.') || name.is_empty() {
                    continue;
                }
                let modified = f
                    .modified()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0);
                out.push(StorageEntry {
                    path: crate::storage::join(&dir, &name),
                    name,
                    is_dir: f.is_directory(),
                    size: f.size() as u64,
                    modified,
                    meta: None,
                });
            }
            Ok(out)
        })
        .await
    }

    async fn upload(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<(), AppError> {
        let dest = foreman_path(dest)?;
        let src = src.to_owned();
        let (host, code) = (self.host.clone(), self.access_code.clone());
        blocking(move || {
            let file = std::fs::File::open(&src)
                .map_err(|e| AppError::Internal(format!("open {}: {e}", src.display())))?;
            let mut ftp = ftps_connect_sync(&host, &code)?;
            // The folder may not exist yet; "already exists" is not an error.
            let _ = ftp.mkdir(format!("/{FOREMAN_DIR}"));
            let mut reader = Counting {
                inner: file,
                count: progress,
            };
            let r = ftp
                .put_file(format!("/{dest}"), &mut reader)
                .map_err(|e| AppError::Driver(format!("ftps upload: {e}")));
            let _ = ftp.quit();
            r.map(|_| ())
        })
        .await
    }

    /// Stored in `/foreman/` under its own readable name ([`card_name`] of `dest`). A
    /// file already there is never overwritten (it may be printing): on a clash the name
    /// gets 6 hex of the MD5, and a file already stored under that tagged name with the
    /// same size is reused, not uploaded again. Returns its path on the card
    /// (`/foreman/<name>`), which is what the start command needs.
    async fn upload_to_print(
        &self,
        dest: &str,
        src: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<String, AppError> {
        let size = tokio::fs::metadata(src)
            .await
            .map_err(|e| AppError::Internal(format!("stat {}: {e}", src.display())))?
            .len();
        let entries = self.list_dir(FOREMAN_DIR).await.unwrap_or_default();
        let taken = |n: &str| entries.iter().find(|e| e.name == n && !e.is_dir);
        let mut name = card_name(dest);
        if taken(&name).is_some() {
            name = card_name_tagged(dest, &file_md5(src).await?);
            if taken(&name).is_some_and(|e| e.size == size) {
                info!(%name, size, "bambu: identical file already in /foreman/, not uploaded again");
                progress.store(size, Ordering::Relaxed);
                return Ok(format!("/{FOREMAN_DIR}/{name}"));
            }
        }
        let stored = format!("{FOREMAN_DIR}/{name}");
        self.upload(&stored, src, progress).await?;
        Ok(format!("/{stored}"))
    }

    async fn download(
        &self,
        path: &str,
        dest: &Path,
        progress: Arc<AtomicU64>,
    ) -> Result<u64, AppError> {
        let (_, body) = self.read_stream(path).await?;
        use futures_util::StreamExt as _;
        let mut body = body;
        let mut out = tokio::fs::File::create(dest)
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let mut total = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            tokio::io::AsyncWriteExt::write_all(&mut out, &chunk)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            total += chunk.len() as u64;
            progress.store(total, Ordering::Relaxed);
        }
        Ok(total)
    }

    async fn read_stream(&self, path: &str) -> Result<(Option<u64>, ByteStream), AppError> {
        let p = clean_path(path)?;
        let (host, code) = (self.host.clone(), self.access_code.clone());
        let bytes = blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &code)?;
            let r = ftp
                .retr_as_buffer(&format!("/{p}"))
                .map_err(|e| AppError::Driver(format!("ftps download: {e}")));
            let _ = ftp.quit();
            r.map(|c| c.into_inner())
        })
        .await?;
        let len = bytes.len() as u64;
        let s: ByteStream = Box::pin(stream::once(async move { Ok(bytes) }));
        Ok((Some(len), s))
    }

    async fn delete_file(&self, path: &str) -> Result<(), AppError> {
        let p = foreman_path(path)?;
        let (host, code) = (self.host.clone(), self.access_code.clone());
        blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &code)?;
            let r = ftp
                .rm(format!("/{p}"))
                .map_err(|e| AppError::Driver(format!("ftps delete: {e}")));
            let _ = ftp.quit();
            r
        })
        .await
    }

    async fn delete_dir(&self, _path: &str) -> Result<(), AppError> {
        Err(AppError::InvalidInput(
            "Foreman deletes single files in /foreman/ only, never folders on the SD card".into(),
        ))
    }

    async fn mkdir(&self, path: &str) -> Result<(), AppError> {
        let p = clean_path(path)?;
        if p != FOREMAN_DIR && foreman_path(&p).is_err() {
            return Err(AppError::InvalidInput(format!(
                "Foreman only creates folders inside /{FOREMAN_DIR}/"
            )));
        }
        let (host, code) = (self.host.clone(), self.access_code.clone());
        blocking(move || {
            let mut ftp = ftps_connect_sync(&host, &code)?;
            let r = ftp.mkdir(format!("/{p}"));
            let _ = ftp.quit();
            // "Already exists" answers with an error too.
            let _ = r;
            Ok(())
        })
        .await
    }

    async fn move_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "the SD card has no move; upload again".into(),
        ))
    }

    async fn copy_entry(&self, _from: &str, _to: &str) -> Result<(), AppError> {
        Err(AppError::NotImplemented(
            "the SD card has no copy; upload again".into(),
        ))
    }

    async fn active_file(&self) -> Result<Option<String>, AppError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_confined_to_the_foreman_folder() {
        assert_eq!(
            foreman_path("foreman/a.gcode.3mf").unwrap(),
            "foreman/a.gcode.3mf"
        );
        assert_eq!(
            foreman_path("/foreman/sub/a.3mf").unwrap(),
            "foreman/sub/a.3mf"
        );
        for bad in [
            "",
            "foreman",
            "foreman/",
            "foremanx/a.3mf",
            "cache/a.3mf",
            "offline-ota.zip",
            "foreman/../model/a.3mf",
            "/",
        ] {
            assert!(foreman_path(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn the_card_name_reads_as_the_file() {
        assert_eq!(
            card_name("Swatch SIM test spool PLA.gcode"),
            "Swatch_SIM_test_spool_PLA.gcode.3mf"
        );
        assert_eq!(card_name("cube (2).gcode.3mf"), "cube_(2).gcode.3mf");
        assert_eq!(card_name("Støtte / ø 5mm.3mf"), "St_tte_5mm.gcode.3mf");
        assert_eq!(card_name("///.gcode"), "foreman.gcode.3mf");
        let long = card_name(&"x".repeat(200));
        assert_eq!(long.len(), 60 + ".gcode.3mf".len());
        // On a clash: 6 hex of the MD5.
        assert_eq!(
            card_name_tagged("Swatch SIM test spool PLA.gcode", "AF3EEB2E5431FFFF"),
            "Swatch_SIM_test_spool_PLA-af3eeb.gcode.3mf"
        );
        for n in [
            card_name("a b/c\\d:e*?.gcode"),
            card_name_tagged("é", "abcdef12"),
        ] {
            assert!(
                n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-()".contains(c)),
                "{n}"
            );
        }
    }

    #[tokio::test]
    async fn file_md5_is_the_real_md5() {
        let p = std::env::temp_dir().join("foreman-md5-test.bin");
        std::fs::write(&p, b"abc").unwrap();
        let m = file_md5(&p).await;
        let _ = std::fs::remove_file(&p);
        assert_eq!(m.unwrap(), "900150983cd24fb0d6963f7d28e17f72");
    }
}

#[cfg(test)]
mod storage_policy_tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    /// A card nobody answers on: a refusal by policy comes back as `InvalidInput` /
    /// `NotImplemented` without a connection; anything allowed gets as far as
    /// connecting and fails there, as a `Driver` error.
    fn card() -> BambuStorage {
        BambuStorage::new("127.0.0.1:1".into(), "00000000".into())
    }
    const OTA: &str = "offline-ota-n2s_v01.04.00.00-20241210144933.zip";

    fn refused<T: std::fmt::Debug>(r: Result<T, AppError>) -> bool {
        matches!(
            r,
            Err(AppError::InvalidInput(_)) | Err(AppError::NotImplemented(_))
        )
    }
    fn reached_the_card<T: std::fmt::Debug>(r: Result<T, AppError>) -> bool {
        matches!(r, Err(AppError::Driver(_)))
    }

    #[tokio::test]
    async fn write_rename_and_delete_outside_foreman_are_refused() {
        let s = card();
        let tmp = std::env::temp_dir().join("bambu-policy-unused");
        for p in [
            "",
            "model",
            OTA,
            "Blank_plate_1.gcode.3mf",
            "foreman", // the folder itself
            "foreman/",
            "foreman/../model/x",
            "../foreman/x",
            "foreman-test/x",
        ] {
            assert!(
                refused(s.upload(p, &tmp, Arc::new(AtomicU64::new(0))).await),
                "upload {p:?}"
            );
            assert!(refused(s.delete_file(p).await), "delete {p:?}");
            assert!(refused(s.delete_dir(p).await), "delete dir {p:?}");
        }
        // Rename / move / copy never happen, inside /foreman/ either.
        for (a, b) in [
            (OTA, "foreman/x.zip"),
            ("foreman/a.3mf", "foreman/b.3mf"),
            ("foreman/a.3mf", "model/a.3mf"),
        ] {
            assert!(refused(s.move_entry(a, b).await), "move {a:?}");
            assert!(refused(s.copy_entry(a, b).await), "copy {a:?}");
        }
        // Folders only inside /foreman/.
        for p in ["", "model", OTA, "timelapse/x"] {
            assert!(refused(s.mkdir(p).await), "mkdir {p:?}");
        }
        // upload_to_print always lands in /foreman/, whatever name it is given.
        // (It reaches the card, which here is not there.)
        let r = s
            .upload_to_print("../../model/x.gcode.3mf", &tmp, Arc::new(AtomicU64::new(0)))
            .await;
        assert!(!refused(r), "upload_to_print is confined, not refused");
    }

    #[tokio::test]
    async fn listing_and_download_are_allowed_anywhere() {
        let s = card();
        for p in ["", "model", "foreman", OTA, "Blank_plate_1.gcode.3mf"] {
            assert!(reached_the_card(s.list_dir(p).await), "list {p:?}");
        }
        for p in [OTA, "Blank_plate_1.gcode.3mf", "foreman/a.gcode.3mf"] {
            assert!(
                reached_the_card(s.read_stream(p).await.map(|_| ())),
                "read {p:?}"
            );
            let out = std::env::temp_dir().join("bambu-policy-dl");
            assert!(
                reached_the_card(s.download(p, &out, Arc::new(AtomicU64::new(0))).await),
                "download {p:?}"
            );
        }
        // Paths that escape the card are refused even for reading.
        assert!(refused(s.list_dir("../etc").await));
        assert!(refused(s.read_stream("../etc/passwd").await.map(|_| ())));
    }
}
