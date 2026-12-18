//! "Download in a Printables window" in the desktop app (doc 24 W6d): Printables import
//! without a sign-in.
//!
//! Printables only hands files to a browser that passes its own browser check, or to a
//! signed-in account. So a separate window shows the model's own page on printables.com;
//! the person presses Download there themselves (the site runs its check in that real
//! browser). Foreman automates nothing in the page: it only catches the files the
//! person downloads, into a folder of its own, then closes the window. The caller hands
//! them to the server's importer. The window is private (incognito), gets no Foreman
//! commands (remote pages have no IPC; its capability file grants nothing) and loads
//! secure pages only.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tauri::{webview::DownloadEvent, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "printables-download";
const POLL: Duration = Duration::from_millis(500);
/// After the last download finished, wait this long for more before closing.
const QUIET: Duration = Duration::from_secs(3);
/// The window closes by itself if nothing is downloaded by then.
const WAIT: Duration = Duration::from_secs(15 * 60);
/// Folder under the app cache where downloads land until they are read.
const DIR: &str = "printables-downloads";

/// The model's files page on printables.com, for a numeric model id only.
pub fn files_url(model_id: &str) -> Option<url::Url> {
    if model_id.is_empty() || model_id.len() > 12 || !model_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    url::Url::parse(&format!(
        "https://www.printables.com/model/{model_id}/files"
    ))
    .ok()
}

/// A safe file name for a download: the last path part, no hidden or empty names.
pub fn safe_name(suggested: &str, n: usize) -> String {
    let base = suggested
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches('.')
        .replace(
            |c: char| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'),
            "_",
        );
    if base.is_empty() {
        format!("printables-file-{n}")
    } else {
        base.chars().take(200).collect()
    }
}

/// Where downloads go for one window: `<cache>/printables-downloads/<run>`.
fn run_dir<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    let root = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join(DIR);
    let dir = root.join(format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[derive(Default)]
struct Downloads {
    /// Requested, by URL → where it is written.
    pending: HashMap<String, PathBuf>,
    done: Vec<PathBuf>,
    last: Option<Instant>,
    n: usize,
}

/// Open the model's Printables page and wait until the person has downloaded something
/// (the files, once no more come for a moment), closed the window (`[]`) or the wait ran
/// out (an error). One window at a time.
pub async fn download<R: Runtime>(
    app: &tauri::AppHandle<R>,
    model_id: &str,
) -> Result<Vec<PathBuf>, String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_focus();
        return Err("The Printables download window is already open.".into());
    }
    let url = files_url(model_id).ok_or("Not a Printables model id.")?;
    let dir = run_dir(app)?;
    let state = Arc::new(Mutex::new(Downloads::default()));
    let (st, into) = (state.clone(), dir.clone());
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(url))
        .title("Printables: press Download to import into Foreman")
        .inner_size(1100.0, 820.0)
        .incognito(true)
        .on_navigation(crate::printables_login::allowed)
        .on_download(move |_webview, event| {
            let Ok(mut d) = st.lock() else {
                return false;
            };
            match event {
                DownloadEvent::Requested { url, destination } => {
                    d.n += 1;
                    let suggested = destination
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_owned)
                        .or_else(|| {
                            url.path_segments()
                                .and_then(|mut s| s.next_back())
                                .map(str::to_owned)
                        })
                        .unwrap_or_default();
                    let mut path = into.join(safe_name(&suggested, d.n));
                    if path.exists() {
                        path = into.join(format!("{}-{}", d.n, safe_name(&suggested, d.n)));
                    }
                    *destination = path.clone();
                    d.pending.insert(url.to_string(), path);
                    true
                }
                DownloadEvent::Finished { url, path, success } => {
                    let wrote = d.pending.remove(url.as_str());
                    if success {
                        if let Some(p) = path.or(wrote) {
                            d.done.push(p);
                        }
                    }
                    d.last = Some(Instant::now());
                    true
                }
                _ => true,
            }
        })
        .build()
        .map_err(|e| e.to_string())?;
    drop(window);
    let started = Instant::now();
    loop {
        tokio::time::sleep(POLL).await;
        let open = app.get_webview_window(LABEL);
        let (done, busy, quiet) = {
            let d = state.lock().map_err(|e| e.to_string())?;
            (
                d.done.clone(),
                !d.pending.is_empty(),
                d.last.is_some_and(|t| t.elapsed() >= QUIET),
            )
        };
        if !done.is_empty() && !busy && quiet {
            if let Some(w) = open {
                let _ = w.destroy();
            }
            tracing::info!(
                files = done.len(),
                "printables: downloaded through the desktop window"
            );
            return Ok(done);
        }
        if open.is_none() {
            // Closed by the person: whatever finished still counts.
            return Ok(done);
        }
        if started.elapsed() > WAIT {
            if let Some(w) = open {
                let _ = w.destroy();
            }
            let _ = std::fs::remove_dir_all(&dir);
            return Err("Nothing was downloaded from Printables within 15 minutes.".into());
        }
    }
}

/// One downloaded file's bytes, read once and then deleted; only files inside this
/// app's Printables download folder.
pub fn take<R: Runtime>(app: &tauri::AppHandle<R>, path: &Path) -> Result<Vec<u8>, String> {
    let root = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join(DIR);
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let file = path.canonicalize().map_err(|e| e.to_string())?;
    if !inside(&root, &file) {
        return Err("Not a Printables download.".into());
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&file);
    if let Some(run) = file.parent() {
        // Removes the run folder once it is empty.
        let _ = std::fs::remove_dir(run);
    }
    Ok(bytes)
}

/// `file` lies strictly inside `root` (both canonical).
fn inside(root: &Path, file: &Path) -> bool {
    file != root && file.starts_with(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_model_ids_open() {
        assert_eq!(
            files_url("359285").map(|u| u.to_string()).as_deref(),
            Some("https://www.printables.com/model/359285/files")
        );
        for bad in ["", "abc", "359285/../x", "1 2", "1234567890123"] {
            assert!(files_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn download_names_stay_in_their_folder() {
        assert_eq!(safe_name("clip.stl", 1), "clip.stl");
        assert_eq!(safe_name("../../etc/passwd", 1), "passwd");
        assert_eq!(safe_name("C:\\x\\model.3mf", 1), "model.3mf");
        assert_eq!(safe_name(".hidden", 1), "hidden");
        assert_eq!(safe_name("", 3), "printables-file-3");
        assert_eq!(safe_name("a:b?.stl", 1), "a_b_.stl");
    }

    #[test]
    fn only_files_inside_the_download_folder_are_read() {
        let root = Path::new("/c/printables-downloads");
        assert!(inside(root, Path::new("/c/printables-downloads/1/a.stl")));
        assert!(!inside(root, Path::new("/c/printables-downloads")));
        assert!(!inside(root, Path::new("/c/other/a.stl")));
        assert!(!inside(root, Path::new("/c/printables-downloads-x/a.stl")));
    }
}
