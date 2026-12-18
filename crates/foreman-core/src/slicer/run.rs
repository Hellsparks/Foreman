//! Running Orca: one process per call, cwd = the job folder (Orca drops
//! `result.json` / `00000.log` in its cwd), niced on Unix, a wall-clock timeout,
//! cancel kills it, progress from `--pipe` (a FIFO, Linux).

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use async_trait::async_trait;
use serde_json::{Map, Value};
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;
use tracing::info;

use super::{
    datadir::DataDir,
    discover::{find_on_path, Launcher},
    output, presets, Ground, OrcaStatus, SliceOutcome, SliceProgress, SliceSpec, SlicerBackend,
};
use crate::error::AppError;

const SHORT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_STDOUT: usize = 8 << 20;

/// How a run ended.
#[derive(Debug)]
pub struct RunOut {
    pub code: Option<i32>,
    pub stdout: String,
}

fn io(e: std::io::Error) -> AppError {
    AppError::Internal(format!("orca: {e}"))
}

/// An Orca on this machine.
pub struct LocalCli {
    launcher: Launcher,
    info: OrcaStatus,
    datadir: DataDir,
    /// `nice` on PATH (Unix): slices run at low priority.
    nice: Option<PathBuf>,
}

impl LocalCli {
    pub fn new(launcher: Launcher, info: OrcaStatus, datadir: DataDir) -> Self {
        let nice = if cfg!(unix) {
            find_on_path("nice", std::env::var_os("PATH").as_deref())
        } else {
            None
        };
        Self {
            launcher,
            info,
            datadir,
            nice,
        }
    }

    pub fn launcher(&self) -> &Launcher {
        &self.launcher
    }

    pub fn datadir(&self) -> &DataDir {
        &self.datadir
    }

    fn command(&self, cwd: &Path) -> tokio::process::Command {
        // Flatpak grants want plain absolute paths (no `..`, no symlinks).
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let dd = canon(self.datadir.root());
        let cwd = canon(cwd);
        let (program, prefix) = self.launcher.argv(&[&cwd, &dd]);
        let mut cmd = match &self.nice {
            Some(nice) => {
                let mut c = tokio::process::Command::new(nice);
                c.arg("-n").arg("10").arg(&program);
                c
            }
            None => tokio::process::Command::new(&program),
        };
        cmd.args(prefix)
            .arg("--datadir")
            .arg(&dd)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        cmd
    }

    /// Run Orca with `args` in `cwd`. Stderr goes to `cwd/orca-stderr.log`.
    pub async fn run(
        &self,
        cwd: &Path,
        args: Vec<OsString>,
        timeout: Duration,
        cancel: &CancellationToken,
        progress: Option<(&Path, &(dyn Fn(SliceProgress) + Send + Sync))>,
    ) -> Result<RunOut, AppError> {
        std::fs::create_dir_all(cwd).map_err(io)?;
        let stderr = std::fs::File::create(cwd.join("orca-stderr.log")).map_err(io)?;
        let mut cmd = self.command(cwd);
        cmd.args(&args).stderr(Stdio::from(stderr));
        let pipe = match progress {
            Some((fifo, _)) => open_pipe(fifo).await,
            None => None,
        };
        let mut child = cmd.spawn().map_err(|e| {
            AppError::Internal(format!(
                "could not start OrcaSlicer ({}): {e}",
                self.launcher.describe()
            ))
        })?;
        let pid = child.id();
        let mut stdout = child.stdout.take();
        let read_out = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(s) = stdout.as_mut() {
                let _ = s.take(MAX_STDOUT as u64).read_to_end(&mut buf).await;
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        let read_pipe = async {
            if let (Some(mut lines), Some((_, cb))) = (pipe, progress) {
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(p) = parse_progress(&line) {
                        cb(p);
                    }
                }
            }
            std::future::pending::<()>().await
        };
        let status = tokio::select! {
            r = child.wait() => Ok(r),
            _ = tokio::time::sleep(timeout) => Err(false),
            _ = cancel.cancelled() => Err(true),
            // Never finishes: the pipe is read until the process ends.
            _ = read_pipe => Err(true),
        };
        if status.is_err() {
            kill_tree(pid).await;
            let _ = child.kill().await;
        }
        // A grandchild that outlives a kill can hold stdout open: don't wait on it.
        let out = tokio::time::timeout(Duration::from_secs(2), read_out)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        match status {
            Ok(Ok(s)) => Ok(RunOut {
                code: s.code(),
                stdout: out,
            }),
            Ok(Err(e)) => Err(io(e)),
            Err(cancelled) => {
                if cancelled {
                    Err(AppError::InvalidInput("cancelled".into()))
                } else {
                    Err(AppError::Internal(format!(
                        "OrcaSlicer took longer than {} s and was stopped",
                        timeout.as_secs()
                    )))
                }
            }
        }
    }
}

/// Kill Orca and everything it started (`nice` → `flatpak` → the sandbox): the
/// process runs in its own group (Unix).
async fn kill_tree(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        let _ = tokio::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    #[cfg(not(unix))]
    let _ = pid;
}

fn parse_progress(line: &str) -> Option<SliceProgress> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
    Some(SliceProgress {
        message: v
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        percent: n("total_percent").min(100),
        plate: n("plate_index"),
        plate_count: n("plate_count"),
    })
}

#[cfg(target_os = "linux")]
type PipeLines = tokio::io::Lines<tokio::io::BufReader<tokio::net::unix::pipe::Receiver>>;
#[cfg(not(target_os = "linux"))]
type PipeLines = tokio::io::Lines<tokio::io::BufReader<tokio::io::Empty>>;

/// A FIFO Orca writes progress lines to. Opened read-write so it never reports
/// end-of-file before Orca opens it (Linux). None where FIFOs aren't available.
#[cfg(target_os = "linux")]
async fn open_pipe(path: &Path) -> Option<PipeLines> {
    use tokio::io::AsyncBufReadExt as _;
    let _ = std::fs::remove_file(path);
    let made = tokio::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);
    if !made {
        tracing::warn!("slicer: no progress pipe (mkfifo failed)");
        return None;
    }
    match tokio::net::unix::pipe::OpenOptions::new()
        .read_write(true)
        .open_receiver(path)
    {
        Ok(rx) => Some(tokio::io::BufReader::new(rx).lines()),
        Err(e) => {
            tracing::warn!("slicer: no progress pipe: {e}");
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
async fn open_pipe(_path: &Path) -> Option<PipeLines> {
    None
}

fn os(s: impl Into<OsString>) -> OsString {
    s.into()
}

fn joined(paths: &[PathBuf], sep: &str) -> OsString {
    let mut out = OsString::new();
    for (i, p) in paths.iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        out.push(p.as_os_str());
    }
    out
}

fn list<T: ToString>(v: &[T]) -> String {
    v.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn xyz(p: &[f64; 3]) -> String {
    format!("{},{},{}", p[0], p[1], p[2])
}

/// Orca's arguments for a slice, in the order its transforms must run
/// (ground before arrange).
pub fn slice_args(spec: &SliceSpec, out_dir: &Path, pipe: Option<&Path>) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![
        os("--load-settings"),
        joined(&[spec.machine.clone(), spec.process.clone()], ";"),
    ];
    if !spec.filaments.is_empty() {
        a.push(os("--load-filaments"));
        a.push(joined(&spec.filaments, ";"));
    }
    // A 3MF project already says which filament each of its objects uses; ids per loaded
    // model would be refused (code -2) because the project has more objects than models.
    let projects_only = !spec.models.is_empty() && spec.models.iter().all(|m| is_3mf(m));
    if !spec.filament_of.is_empty() && spec.filaments.len() > 1 && !projects_only {
        a.push(os("--load-filament-ids"));
        a.push(os(list(&spec.filament_of)));
    }
    if spec.copies.iter().any(|c| *c > 1) {
        a.push(os("--clone-objects"));
        a.push(os(list(&spec.copies)));
    }
    match &spec.ground {
        Some(Ground::Point { point }) => {
            a.push(os("--ground-face-point"));
            a.push(os(xyz(point)));
        }
        Some(Ground::Normal { normal }) => {
            a.push(os("--ground-face-normal"));
            a.push(os(xyz(normal)));
        }
        Some(Ground::Largest) => a.push(os("--ground-largest-face")),
        None => {}
    }
    if let Some(y) = spec.align_to_y {
        a.push(os(format!("--align-to-y-axis={}", u8::from(y))));
    }
    a.push(os("--orient"));
    a.push(os(if spec.orient { "1" } else { "0" }));
    a.push(os("--arrange"));
    a.push(os(if spec.arrange { "1" } else { "0" }));
    a.push(os("--slice"));
    a.push(os(spec.plate.to_string()));
    a.push(os("--mstpp"));
    a.push(os(spec.timeout.as_secs().max(1).to_string()));
    a.push(os("--export-3mf"));
    a.push(os(&spec.output_name));
    a.push(os("--export-statistics"));
    a.push(os("--outputdir"));
    a.push(out_dir.as_os_str().to_owned());
    if let Some(p) = pipe {
        a.push(os("--pipe"));
        a.push(p.as_os_str().to_owned());
    }
    // A 3MF saved by a newer Bambu Studio (most MakerWorld downloads) is refused
    // with code -24 unless Orca may load it; settings it doesn't know are dropped.
    if spec.models.iter().any(|m| is_3mf(m)) {
        a.push(os("--allow-newer-file"));
    }
    for m in &spec.models {
        a.push(m.as_os_str().to_owned());
    }
    a
}

fn is_3mf(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("3mf"))
}

/// Orca's log says a model came from a newer Bambu Studio than it knows
/// ("Version Check: File Version … not supported by current cli version …").
pub fn newer_file_in_log(log: &str) -> bool {
    log.lines()
        .any(|l| l.contains("Version Check:") && l.contains("not supported"))
}

/// "02.06.00.51" / "2.5.3" → [2, 6, 0, 51] / [2, 5, 3].
fn version_parts(v: &str) -> Vec<u32> {
    v.trim()
        .split('.')
        .map_while(|p| p.trim().parse::<u32>().ok())
        .collect()
}

/// A project's saved app version is newer than this Orca's, as Orca's own "Version
/// Check" compares them (major, then minor). Unknown versions count as not newer.
pub fn newer_than(file: &str, orca: &str) -> bool {
    let (f, o) = (version_parts(file), version_parts(orca));
    if f.len() < 2 || o.len() < 2 {
        return false;
    }
    (f[0], f[1]) > (o[0], o[1])
}

/// The app version a 3MF project was saved with (`version` in its project settings).
fn project_version(path: &Path) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("Metadata/project_settings.config").ok()?,
        &mut text,
    )
    .ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("version")?.as_str().map(str::to_owned)
}

/// Shown with a slice of a 3MF made in a newer Bambu Studio.
pub const NEWER_FILE_NOTE: &str =
    "Made in a newer Bambu Studio than this OrcaSlicer: some of the project's own settings may not carry over.";

/// Orca's last stdout/stderr lines, for an error message.
fn tail(cwd: &Path, stdout: &str) -> String {
    let err = std::fs::read_to_string(cwd.join("orca-stderr.log")).unwrap_or_default();
    let text = format!("{stdout}\n{err}");
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Gtk-") && !l.contains("Gtk-Message"))
        .collect();
    lines[lines.len().saturating_sub(4)..].join(" · ")
}

#[async_trait]
impl SlicerBackend for LocalCli {
    fn info(&self) -> OrcaStatus {
        self.info.clone()
    }

    async fn slice(
        &self,
        spec: &SliceSpec,
        progress: &(dyn Fn(SliceProgress) + Send + Sync),
        cancel: CancellationToken,
    ) -> Result<SliceOutcome, AppError> {
        let out_dir = spec.job_dir.join("out");
        std::fs::create_dir_all(&out_dir).map_err(io)?;
        let fifo = spec.job_dir.join("progress.pipe");
        let use_pipe = cfg!(target_os = "linux");
        let mut args = slice_args(spec, &out_dir, use_pipe.then_some(fifo.as_path()));
        // Developers: FOREMAN_ORCA_DEBUG=1 makes Orca write its full log (00000.log in
        // the job folder), also when it crashes.
        if std::env::var_os("FOREMAN_ORCA_DEBUG").is_some() {
            args.splice(0..0, [os("--debug"), os("5")]);
        }
        let started = std::time::Instant::now();
        let run = self
            .run(
                &spec.job_dir,
                args,
                spec.timeout,
                &cancel,
                use_pipe.then_some((fifo.as_path(), progress)),
            )
            .await;
        let _ = std::fs::remove_file(&fifo);
        let run = run?;
        let result = output::read_result(&out_dir.join("result.json"))
            .or_else(|| output::read_result(&spec.job_dir.join("result.json")));
        let three_mf = out_dir.join(&spec.output_name);
        info!(
            code = ?run.code,
            secs = started.elapsed().as_secs_f32(),
            "slicer: orca finished"
        );
        let result = match result {
            Some(mut r) if r.ok() && three_mf.is_file() => {
                let log = std::fs::read_to_string(spec.job_dir.join("00000.log")).unwrap_or_default();
                let orca = self.info.version.as_deref().unwrap_or("");
                let newer = spec.models.iter().filter(|m| is_3mf(m)).any(|m| {
                    project_version(m).is_some_and(|v| newer_than(&v, orca))
                });
                if newer || newer_file_in_log(&log) {
                    r.warnings.push(output::SliceWarning {
                        class: Some("foreman_newer_3mf".into()),
                        message: NEWER_FILE_NOTE.into(),
                        reason: NEWER_FILE_NOTE.into(),
                    });
                }
                r
            }
            Some(r) if r.return_code == -24 => {
                return Err(AppError::InvalidInput(format!(
                    "This 3MF was made in a newer Bambu Studio than OrcaSlicer {} can open, even when told to try. Update OrcaSlicer, or slice the model in Bambu Studio (code -24)",
                    self.info.version.as_deref().unwrap_or("")
                )))
            }
            Some(r) if !r.ok() => {
                return Err(AppError::InvalidInput(format!(
                    "OrcaSlicer could not slice: {} (code {})",
                    r.message.trim_end_matches('.'),
                    r.return_code
                )))
            }
            _ => {
                // Raw output after a "Details:" line: the Slicer shows it behind a toggle.
                return Err(AppError::Internal(format!(
                    "OrcaSlicer stopped without finishing (it crashed while reading or slicing this file).\n\nDetails:\nexit {:?} · {}",
                    run.code,
                    tail(&spec.job_dir, &run.stdout)
                )));
            }
        };
        let gcode = output::plate_files(&out_dir, ".gcode")
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        Ok(SliceOutcome {
            plates: output::read_all_stats(&out_dir),
            result,
            three_mf,
            gcode,
        })
    }

    async fn export_settings(
        &self,
        job_dir: &Path,
        machine: &Path,
        process: &Path,
        filaments: &[PathBuf],
    ) -> Result<Map<String, Value>, AppError> {
        let dest = job_dir.join("settings.json");
        let mut args = vec![
            os("--load-settings"),
            joined(&[machine.to_path_buf(), process.to_path_buf()], ";"),
        ];
        if !filaments.is_empty() {
            args.push(os("--load-filaments"));
            args.push(joined(filaments, ";"));
        }
        args.push(os("--export-settings"));
        args.push(dest.as_os_str().to_owned());
        let run = self
            .run(
                job_dir,
                args,
                SHORT_TIMEOUT,
                &CancellationToken::new(),
                None,
            )
            .await?;
        let text = std::fs::read_to_string(&dest).map_err(|_| {
            AppError::InvalidInput(format!(
                "OrcaSlicer could not load these presets: {}",
                tail(job_dir, &run.stdout)
            ))
        })?;
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => Ok(m),
            _ => Err(AppError::Internal(
                "OrcaSlicer wrote unreadable settings".into(),
            )),
        }
    }

    async fn inspect_mesh(&self, job_dir: &Path, model: &Path) -> Result<Value, AppError> {
        let args = vec![os("--inspect-mesh"), model.as_os_str().to_owned()];
        let run = self
            .run(
                job_dir,
                args,
                SHORT_TIMEOUT,
                &CancellationToken::new(),
                None,
            )
            .await?;
        output::json_in_stdout(&run.stdout).ok_or_else(|| {
            AppError::InvalidInput(format!(
                "OrcaSlicer could not read the model: {}",
                tail(job_dir, &run.stdout)
            ))
        })
    }

    async fn system_presets(&self, job_dir: &Path) -> Result<Vec<presets::PresetEntry>, AppError> {
        // A preset whose parent can't exist: Orca loads every system bundle while
        // looking for it, logs each preset, then gives up. Nothing is sliced.
        let probe = presets::Overlay::new(
            presets::PresetKind::Machine,
            "foreman-preset-scan",
            "foreman: no such preset",
        )
        .write(&self.datadir, super::datadir::FOREMAN_USER)?;
        let log = job_dir.join("presets.log");
        let args = vec![
            os("--debug"),
            os("5"),
            os("--logfile"),
            log.as_os_str().to_owned(),
            os("--load-settings"),
            probe.as_os_str().to_owned(),
            os("--export-settings"),
            job_dir.join("unused.json").into_os_string(),
        ];
        let res = self
            .run(
                job_dir,
                args,
                SHORT_TIMEOUT,
                &CancellationToken::new(),
                None,
            )
            .await;
        let _ = std::fs::remove_file(&probe);
        res?;
        let text = std::fs::read_to_string(&log).map_err(|e| {
            AppError::Internal(format!(
                "OrcaSlicer wrote no preset log ({e}): {}",
                tail(job_dir, "")
            ))
        })?;
        let list = presets::parse_preset_log(&text);
        if list.is_empty() {
            return Err(AppError::Internal(
                "OrcaSlicer listed no system presets (are its profiles in the datadir?)".into(),
            ));
        }
        Ok(list)
    }
}
