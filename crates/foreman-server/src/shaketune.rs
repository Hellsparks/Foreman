//! Shake&Tune archive (doc 15, W-ST1): copies result graphs and raw data from a
//! Klipper printer into the data directory, one `shaketune_run` row each.
//! It only ever reads from the printer (GET requests), and never deletes there.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use foreman_core::{
    driver::ShakeTuneCaps,
    error::AppError,
    events::{AttentionItemEvent, ServerEvent},
    repo::{
        self,
        shaketune::{NewRun, Run, RunParams},
    },
    shaketune::{self as st, ConsoleLine, Kind, Measurement},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, Mutex};
use tracing::{info, warn};
use ts_rs::TS;

use crate::state::AppState;

/// `setting` key: how many runs per printer keep their raw recording.
const KEEP_RAW_KEY: &str = "shaketune.keep_raw_runs";
pub const DEFAULT_KEEP_RAW: u32 = 20;
/// Attention kind for a printer that keeps no raw data.
const RAW_KIND: &str = "shaketune_raw";
/// A graph older than this when first seen was already on the printer.
const IMPORTED_AFTER: f64 = 600.0;
/// Wait after a change before scanning, so the X and Y results land together.
const SETTLE: Duration = Duration::from_secs(3);
/// Wait before looking again at a printer that was too busy to copy from.
const BUSY_RETRY: Duration = Duration::from_secs(60);
const MAX_PNG: usize = 32 * 1024 * 1024;
const MAX_RAW: usize = 128 * 1024 * 1024;

/// Result of one scan.
#[derive(Debug, Default, Serialize, TS)]
#[ts(export, rename = "ShakeTuneScan")]
pub struct ScanReport {
    /// Runs copied by this scan.
    pub added: u32,
    /// Graphs found on the printer.
    pub on_printer: u32,
    /// Of those, how many had raw data next to them.
    pub with_raw: u32,
    /// Results that could not be copied, with the reason.
    pub problems: Vec<String>,
    /// New results were left for later because the printer was busy.
    pub deferred: bool,
}

pub async fn keep_raw_runs(state: &AppState) -> Result<u32, AppError> {
    Ok(repo::setting::get(&state.foreman_db.pool, KEEP_RAW_KEY)
        .await?
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_KEEP_RAW))
}

pub async fn set_keep_raw_runs(state: &AppState, keep: u32) -> Result<(), AppError> {
    repo::setting::set(&state.foreman_db.pool, KEEP_RAW_KEY, &keep.to_string()).await?;
    for p in repo::printer::list(&state.foreman_db.pool).await? {
        prune_raw(state, p.id).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

type ScanLocks = Arc<Mutex<HashMap<i64, Arc<Mutex<()>>>>>;

/// Collects "results changed" printer ids from the bus. Call it before the
/// drivers start, so the first connect is not missed while the server is still
/// being set up.
pub fn watch(mut events: broadcast::Receiver<ServerEvent>) -> mpsc::UnboundedReceiver<i64> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(ServerEvent::ShakeTuneChanged { printer_id }) => {
                    if tx.send(printer_id).is_err() {
                        break;
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    rx
}

/// Scans a printer whenever its driver reports Shake&Tune changes.
pub fn start(state: AppState, mut changes: mpsc::UnboundedReceiver<i64>) {
    let locks: ScanLocks = Arc::default();
    let waiting: Arc<Mutex<HashSet<i64>>> = Arc::default();
    let stored = state.clone();
    tokio::spawn(async move {
        if let Err(e) = upgrade_analysis(&stored).await {
            warn!("shaketune: could not upgrade stored runs: {e}");
        }
    });
    tokio::spawn(async move {
        while let Some(printer_id) = changes.recv().await {
            // One pending scan per printer covers every change before it starts.
            if !waiting.lock().await.insert(printer_id) {
                continue;
            }
            let lock = Arc::clone(locks.lock().await.entry(printer_id).or_default());
            let (state, waiting) = (state.clone(), Arc::clone(&waiting));
            tokio::spawn(async move {
                tokio::time::sleep(SETTLE).await;
                let _one = lock.lock().await;
                loop {
                    waiting.lock().await.remove(&printer_id);
                    match scan(&state, printer_id).await {
                        Ok(r) if r.deferred => {
                            // A newer change has its own scan queued; else try again.
                            if waiting.lock().await.insert(printer_id) {
                                tokio::time::sleep(BUSY_RETRY).await;
                                continue;
                            }
                        }
                        Ok(r) if r.added > 0 || !r.problems.is_empty() => info!(
                            printer_id,
                            added = r.added,
                            on_printer = r.on_printer,
                            with_raw = r.with_raw,
                            problems = ?r.problems,
                            "shaketune: scanned"
                        ),
                        Ok(_) => {}
                        Err(e) => warn!(printer_id, "shaketune: scan failed: {e}"),
                    }
                    break;
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Moonraker (GET only)
// ---------------------------------------------------------------------------

struct Moonraker {
    base: reqwest::Url,
    api_key: Option<String>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Wrapped<T> {
    result: T,
}

#[derive(Deserialize, Default)]
struct Directory {
    #[serde(default)]
    files: Vec<RemoteFile>,
}

#[derive(Deserialize)]
struct RemoteFile {
    filename: String,
    modified: f64,
}

fn driver(e: impl std::fmt::Display) -> AppError {
    AppError::Driver(format!("moonraker: {e}"))
}

impl Moonraker {
    fn url(&self, segments: &[&str]) -> Result<reqwest::Url, AppError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| driver("bad address"))?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    async fn send(&self, url: reqwest::Url) -> Result<reqwest::Response, AppError> {
        let req = self.http.get(url);
        let req = match &self.api_key {
            Some(k) if !k.is_empty() => req.header("X-Api-Key", k),
            _ => req,
        };
        req.send().await.map_err(driver)
    }

    async fn json<T: DeserializeOwned>(&self, url: reqwest::Url) -> Result<T, AppError> {
        let res = self.send(url).await?.error_for_status().map_err(driver)?;
        Ok(res.json::<Wrapped<T>>().await.map_err(driver)?.result)
    }

    /// Files of a directory under the config root; a missing one is empty.
    async fn files(&self, path: &str) -> Result<Vec<RemoteFile>, AppError> {
        let mut url = self.url(&["server", "files", "directory"])?;
        url.query_pairs_mut().append_pair("path", path);
        let res = self.send(url).await?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let res = res.error_for_status().map_err(driver)?;
        Ok(res
            .json::<Wrapped<Directory>>()
            .await
            .map_err(driver)?
            .result
            .files)
    }

    async fn download(&self, path: &str, limit: usize) -> Result<Vec<u8>, AppError> {
        let mut segments = vec!["server", "files"];
        segments.extend(path.split('/').filter(|s| !s.is_empty()));
        let url = self.url(&segments)?;
        let mut res = self.send(url).await?.error_for_status().map_err(driver)?;
        let mut out = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(driver)? {
            if out.len() + chunk.len() > limit {
                return Err(driver(format!("{path} is larger than {limit} bytes")));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Recent console lines; empty when Moonraker does not give them.
    /// Printing, moving or running a macro. An unanswered query counts as idle:
    /// a shut down Klipper has nothing to disturb.
    async fn busy(&self) -> bool {
        let Ok(mut url) = self.url(&["printer", "objects", "query"]) else {
            return false;
        };
        url.set_query(Some("idle_timeout&print_stats"));
        let Ok(v) = self.json::<Value>(url).await else {
            return false;
        };
        v["status"]["idle_timeout"]["state"] == "Printing"
            || v["status"]["print_stats"]["state"] == "printing"
    }

    async fn console(&self) -> Vec<ConsoleLine> {
        #[derive(Deserialize)]
        struct Store {
            gcode_store: Vec<ConsoleLine>,
        }
        let Ok(mut url) = self.url(&["server", "gcode_store"]) else {
            return Vec::new();
        };
        url.query_pairs_mut().append_pair("count", "1000");
        match self.json::<Store>(url).await {
            Ok(s) => s.gcode_store,
            Err(e) => {
                warn!("shaketune: no console history: {e}");
                Vec::new()
            }
        }
    }

    async fn info(&self, segments: &[&str]) -> Option<Value> {
        self.json::<Value>(self.url(segments).ok()?).await.ok()
    }

    async fn klipper_version(&self) -> Option<String> {
        let info = self.info(&["printer", "info"]).await?;
        info.get("software_version")?.as_str().map(str::to_owned)
    }

    /// Shake&Tune's version as Moonraker's update manager knows it.
    async fn shaketune_version(&self) -> Option<String> {
        let status = self.info(&["machine", "update", "status"]).await?;
        status
            .get("version_info")?
            .as_object()?
            .iter()
            .find(|(name, _)| name.to_ascii_lowercase().contains("shaketune"))
            .and_then(|(_, v)| v.get("version")?.as_str().map(str::to_owned))
    }

    /// The result folder as a path under Moonraker's `config` root.
    async fn result_path(&self, configured: &str) -> Result<String, AppError> {
        #[derive(Deserialize)]
        struct Root {
            name: String,
            path: String,
        }
        let roots: Vec<Root> = self.json(self.url(&["server", "files", "roots"])?).await?;
        let root = roots.iter().find(|r| r.name == "config");
        relative_folder(configured, root.map(|r| r.path.as_str())).ok_or_else(|| {
            AppError::InvalidInput(format!(
                "Shake&Tune result folder {configured} is outside the printer's config folder"
            ))
        })
    }
}

/// `config/<folder>` for a configured result folder, if it is inside the config root.
fn relative_folder(configured: &str, config_root: Option<&str>) -> Option<String> {
    let configured = configured.trim_end_matches('/');
    let under_root = config_root
        .map(|r| r.trim_end_matches('/'))
        .and_then(|r| configured.strip_prefix(r))
        .and_then(|rest| rest.strip_prefix('/'));
    let rest = under_root.or_else(|| configured.split_once("/config/").map(|(_, rest)| rest))?;
    let safe = rest
        .split('/')
        .all(|s| !s.is_empty() && s != "." && s != "..");
    safe.then(|| format!("config/{rest}"))
}

async fn moonraker(state: &AppState, printer_id: i64) -> Result<Moonraker, AppError> {
    let printer = repo::printer::get(&state.foreman_db.pool, printer_id).await?;
    // A printer with one address has no path rows.
    let url = match state.driver_manager.get_active_path(printer_id).await {
        Some((_, path)) => Some(path.url),
        None => printer.primary_url,
    }
    .filter(|u| !u.is_empty())
    .ok_or_else(|| AppError::Driver("printer has no address".into()))?;
    Ok(Moonraker {
        base: reqwest::Url::parse(&url).map_err(driver)?,
        api_key: printer.api_key,
        http: reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(driver)?,
    })
}

async fn caps(state: &AppState, printer_id: i64) -> Result<ShakeTuneCaps, AppError> {
    state
        .driver_manager
        .get_capabilities(printer_id)
        .await
        .and_then(|c| c.shaketune)
        .ok_or_else(|| AppError::InvalidInput("Shake&Tune is not installed on this printer".into()))
}

// ---------------------------------------------------------------------------
// Scan
// ---------------------------------------------------------------------------

fn run_dir(printer_id: i64, kind: Kind) -> String {
    format!("shaketune/{printer_id}/{}", kind.as_str())
}

fn safe_name(stem: &str) -> bool {
    !stem.is_empty()
        && !stem.starts_with('.')
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// A whole PNG: a graph still being written has no end chunk yet.
fn complete_png(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n") && data.ends_with(b"IEND\xae\x42\x60\x82")
}

fn when(unix: f64) -> DateTime<Utc> {
    Utc.timestamp_opt(unix as i64, 0)
        .single()
        .unwrap_or_else(Utc::now)
}

async fn write(data_dir: &Path, rel: &str, data: &[u8]) -> Result<(), AppError> {
    let path = data_dir.join(rel);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(io)?;
    }
    tokio::fs::write(path, data).await.map_err(io)
}

fn io(e: std::io::Error) -> AppError {
    AppError::Internal(format!("shaketune file: {e}"))
}

/// Reads and copies everything on the printer that is not stored yet.
pub async fn scan(state: &AppState, printer_id: i64) -> Result<ScanReport, AppError> {
    let caps = caps(state, printer_id).await?;
    raw_data_attention(state, printer_id, caps.keep_raw_data).await?;
    let mr = moonraker(state, printer_id).await?;
    let root = mr.result_path(&caps.result_folder).await?;
    let mut report = ScanReport::default();
    // Fetched once, only when there is something new.
    let mut printer: Option<(Vec<ConsoleLine>, Option<String>, Option<String>)> = None;

    for folder in st::FOLDERS {
        let dir = format!("{root}/{folder}");
        let files = mr.files(&dir).await?;
        let names: HashSet<&str> = files.iter().map(|f| f.filename.as_str()).collect();
        // Oldest first, so "the run before" is already stored.
        let mut graphs: Vec<&RemoteFile> = files
            .iter()
            .filter(|f| f.filename.ends_with(".png"))
            .collect();
        graphs.sort_by(|a, b| a.modified.total_cmp(&b.modified));
        for png in graphs {
            let stem = png.filename.trim_end_matches(".png");
            let Some(kind) = Kind::of(folder, stem).filter(|_| safe_name(stem)) else {
                continue;
            };
            report.on_printer += 1;
            let raw_name = [format!("{stem}.stdata"), format!("{stem}.csv")]
                .into_iter()
                .find(|n| names.contains(n.as_str()));
            report.with_raw += u32::from(raw_name.is_some());
            if repo::shaketune::exists(&state.foreman_db.pool, printer_id, kind, stem).await? {
                continue;
            }
            // Downloading loads the printer's computer, which also feeds its
            // motion: never while it is printing or measuring.
            if printer.is_none() {
                if mr.busy().await {
                    report.deferred = true;
                    return Ok(report);
                }
                printer = Some((
                    mr.console().await,
                    mr.klipper_version().await,
                    mr.shaketune_version().await,
                ));
            }
            let Some((console, klipper, version)) = &printer else {
                continue;
            };
            let graph = match mr
                .download(&format!("{dir}/{}", png.filename), MAX_PNG)
                .await
            {
                Ok(data) if complete_png(&data) => data,
                Ok(_) => {
                    report.problems.push(format!("{stem}: graph is incomplete"));
                    continue;
                }
                Err(e) => {
                    report.problems.push(format!("{stem}: {e}"));
                    continue;
                }
            };
            let base = format!("{}/{stem}", run_dir(printer_id, kind));
            let png_path = format!("{base}.png");
            write(&state.data_dir, &png_path, &graph).await?;
            let mut raw_path = None;
            if let Some(name) = &raw_name {
                match mr.download(&format!("{dir}/{name}"), MAX_RAW).await {
                    Ok(data) => {
                        let ext = name.rsplit('.').next().unwrap_or("stdata");
                        let rel = format!("{base}.{ext}");
                        write(&state.data_dir, &rel, &data).await?;
                        raw_path = Some(rel);
                    }
                    Err(e) => report.problems.push(format!("{stem}: raw data: {e}")),
                }
            }
            let params = RunParams {
                command: st::command_for(kind, console, png.modified),
                kinematics: caps.kinematics.clone(),
                max_freq: caps.max_freq,
                klipper_version: klipper.clone(),
                scv: caps.square_corner_velocity,
            };
            let age = Utc::now().timestamp() as f64 - png.modified;
            let new = NewRun {
                printer_id,
                kind,
                stem,
                ran_at: when(png.modified),
                source: if age > IMPORTED_AFTER {
                    "imported"
                } else {
                    "watched"
                },
                params: &params,
                console: &st::console_for(kind, console, png.modified),
                png_path: &png_path,
                raw_path: raw_path.as_deref(),
                st_version: version.as_deref(),
            };
            let Some(id) = repo::shaketune::insert(&state.foreman_db.pool, &new).await? else {
                continue;
            };
            report.added += 1;
            if raw_path.is_some() {
                if let Err(e) = recompute(state, id).await {
                    report.problems.push(format!("{stem}: {e}"));
                }
            }
        }
    }
    // Runs analysed without this printer's SCV get it now that it is known.
    if let Some(scv) = caps.square_corner_velocity {
        for run in repo::shaketune::list(&state.foreman_db.pool, Some(printer_id), None).await? {
            if run.has_raw && run.metrics.scv_assumed {
                if let Err(e) = recompute_with(state, run.id, Some(scv)).await {
                    report.problems.push(format!("{}: {e}", run.stem));
                }
            }
        }
    }
    if report.added > 0 {
        prune_raw(state, printer_id).await?;
        let _ = state
            .driver_manager
            .bus()
            .send(ServerEvent::ShakeTuneArchived { printer_id });
    }
    Ok(report)
}

/// Computes the runs an older version analysed again, where the raw data is
/// still here.
pub async fn upgrade_analysis(state: &AppState) -> Result<(), AppError> {
    for run in repo::shaketune::list(&state.foreman_db.pool, None, None).await? {
        if run.has_raw && run.metrics.version < st::ANALYSIS_VERSION {
            if let Err(e) = recompute(state, run.id).await {
                warn!(run = run.id, "shaketune: recompute failed: {e}");
            }
        }
    }
    Ok(())
}

/// Curves and metrics again, from the stored raw data.
pub async fn recompute(state: &AppState, id: i64) -> Result<(), AppError> {
    let run = repo::shaketune::get(&state.foreman_db.pool, id).await?;
    // The run's own setting, else what the printer says now.
    let scv = match run.params.scv {
        Some(v) => Some(v),
        None => caps(state, run.printer_id)
            .await
            .ok()
            .and_then(|c| c.square_corner_velocity),
    };
    recompute_with(state, id, scv).await
}

async fn recompute_with(state: &AppState, id: i64, scv: Option<f64>) -> Result<(), AppError> {
    let pool = &state.foreman_db.pool;
    let run: Run = repo::shaketune::get(pool, id).await?;
    let (_, raw) = repo::shaketune::paths(pool, id).await?;
    let raw =
        raw.ok_or_else(|| AppError::InvalidInput("this run has no raw data stored".into()))?;
    let path: PathBuf = state.data_dir.join(&raw);
    let data = tokio::fs::read(&path).await.map_err(io)?;
    let analysed = tokio::task::spawn_blocking(move || {
        let measurements: Vec<Measurement> = if raw.ends_with(".csv") {
            vec![st::read_csv(&run.stem, &String::from_utf8_lossy(&data))?]
        } else {
            st::read_stdata(&data)?
        };
        st::analyse(
            run.kind,
            &measurements,
            run.params.max_freq,
            run.params.kinematics.as_deref(),
            st::Printer {
                scv,
                klipper_version: run.params.klipper_version.as_deref(),
            },
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("shaketune analysis: {e}")))??;
    if let Some((curves, metrics)) = analysed {
        repo::shaketune::set_analysis(pool, id, &curves, &metrics).await?;
    }
    Ok(())
}

/// Deletes Foreman's raw copies beyond the newest N runs. Graphs, curves and
/// notes stay.
async fn prune_raw(state: &AppState, printer_id: i64) -> Result<(), AppError> {
    let keep = keep_raw_runs(state).await?;
    let pool = &state.foreman_db.pool;
    for (id, rel) in repo::shaketune::raw_beyond(pool, printer_id, keep).await? {
        match tokio::fs::remove_file(state.data_dir.join(&rel)).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        repo::shaketune::clear_raw(pool, id).await?;
    }
    Ok(())
}

/// One Attention item per printer that keeps no raw data; raised once, so
/// dismissing it sticks.
async fn raw_data_attention(
    state: &AppState,
    printer_id: i64,
    keeps: bool,
) -> Result<(), AppError> {
    let pool = &state.foreman_db.pool;
    let flag = format!("shaketune.raw_notice.{printer_id}");
    let raised = repo::setting::get(pool, &flag).await?.as_deref() == Some("1");
    if keeps {
        if !raised {
            return Ok(());
        }
        let open = repo::attention::list_active(pool).await?;
        for item in open
            .iter()
            .filter(|i| i.printer_id == Some(printer_id) && i.kind == RAW_KIND)
        {
            repo::attention::dismiss(pool, item.id).await?;
            let _ = state
                .driver_manager
                .bus()
                .send(ServerEvent::AttentionCleared {
                    item_id: item.id,
                    printer_id: Some(printer_id),
                });
        }
        return repo::setting::set(pool, &flag, "0").await;
    }
    if raised {
        return Ok(());
    }
    let name = repo::printer::get(pool, printer_id).await?.name;
    let title = format!("{name}: Shake&Tune keeps no raw data");
    let body = "Foreman saves the graphs, but cannot compare or overlay runs without the raw \
                recordings. Set keep_raw_data: True in [shaketune] on the printer.";
    let raised =
        repo::attention::raise(pool, Some(printer_id), RAW_KIND, &title, Some(body)).await?;
    repo::setting::set(pool, &flag, "1").await?;
    let Some(raised) = raised else {
        return Ok(());
    };
    let item = raised.item;
    let _ = state
        .driver_manager
        .bus()
        .send(ServerEvent::attention_raised(
            raised.created,
            AttentionItemEvent {
                id: item.id,
                printer_id: Some(printer_id),
                kind: RAW_KIND.to_owned(),
                title: item.title,
                body: item.body,
            },
        ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_folder_inside_the_config_root() {
        let root = Some("/home/pi/printer_data/config");
        let of = |f| relative_folder(f, root);
        assert_eq!(
            of("/home/pi/printer_data/config/ShakeTune_results/").as_deref(),
            Some("config/ShakeTune_results")
        );
        assert_eq!(
            of("~/printer_data/config/ShakeTune_results").as_deref(),
            Some("config/ShakeTune_results")
        );
        assert_eq!(of("/tmp/results"), None);
        assert_eq!(of("~/printer_data/config/../x"), None);
    }

    #[test]
    fn half_written_graphs_are_not_taken() {
        assert!(complete_png(b"\x89PNG\r\n\x1a\nxxxxIEND\xae\x42\x60\x82"));
        assert!(!complete_png(b"\x89PNG\r\n\x1a\nxxxx"));
    }
}
