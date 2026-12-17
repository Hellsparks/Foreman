//! Find an OrcaSlicer however it is installed, and probe it.
//!
//! Order (owner rule: Foreman doesn't care how Orca is installed, only that it is
//! available): the settings override → `orca-slicer` / `OrcaSlicer` on PATH →
//! Flatpak `com.orcaslicer.OrcaSlicer` (user, then system) → AppImages in
//! `~/Applications`, `~/.local/bin`, `/opt` → the default install paths on Windows
//! and macOS. The first candidate whose `--help` shows a new enough version with
//! every flag Foreman uses wins.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{version, Version, MIN_VERSION, REQUIRED_FLAGS};

pub const FLATPAK_APP: &str = "com.orcaslicer.OrcaSlicer";
const PATH_NAMES: &[&str] = &["orca-slicer", "OrcaSlicer", "orcaslicer"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// How an Orca was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LaunchKind {
    /// The path set in Foreman's settings.
    Override,
    /// A program on PATH.
    Path,
    FlatpakUser,
    FlatpakSystem,
    AppImage,
    /// The default install folder (Windows, macOS).
    Installed,
}

/// How to start one Orca: a program plus fixed arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Launcher {
    pub kind: LaunchKind,
    pub program: PathBuf,
    /// Flatpak: the install's folder (`flatpak info --show-location`).
    pub flatpak_location: Option<PathBuf>,
}

impl Launcher {
    pub fn new(kind: LaunchKind, program: impl Into<PathBuf>) -> Self {
        Self {
            kind,
            program: program.into(),
            flatpak_location: None,
        }
    }

    fn flatpak_scope(&self) -> Option<&'static str> {
        match self.kind {
            LaunchKind::FlatpakUser => Some("--user"),
            LaunchKind::FlatpakSystem => Some("--system"),
            _ => None,
        }
    }

    /// Program and arguments up to Orca's own options. A Flatpak run is given
    /// access to `grant` (job folder, datadir) for this run only, never a global
    /// override.
    pub fn argv(&self, grant: &[&Path]) -> (PathBuf, Vec<OsString>) {
        let mut args: Vec<OsString> = Vec::new();
        if let Some(scope) = self.flatpak_scope() {
            args.push("run".into());
            args.push(scope.into());
            for g in grant {
                let mut a = OsString::from("--filesystem=");
                a.push(g.as_os_str());
                args.push(a);
            }
            args.push("--command=orca-slicer".into());
            args.push(FLATPAK_APP.into());
        }
        (self.program.clone(), args)
    }

    /// "Flatpak (system) com.orcaslicer.OrcaSlicer", "/usr/bin/orca-slicer".
    pub fn describe(&self) -> String {
        match self.kind {
            LaunchKind::FlatpakUser => format!("Flatpak (user) {FLATPAK_APP}"),
            LaunchKind::FlatpakSystem => format!("Flatpak (system) {FLATPAK_APP}"),
            LaunchKind::Override => format!("{} (set in settings)", self.program.display()),
            LaunchKind::Path => format!("{} (on PATH)", self.program.display()),
            LaunchKind::AppImage => format!("{} (AppImage)", self.program.display()),
            LaunchKind::Installed => format!("{} (installed)", self.program.display()),
        }
    }

    /// Folders that may hold the install's bundled `profiles/*.opc`.
    pub fn profile_dirs(&self) -> Vec<PathBuf> {
        if let Some(loc) = &self.flatpak_location {
            return vec![loc.join("files/share/OrcaSlicer/profiles")];
        }
        if self.kind == LaunchKind::AppImage {
            return vec![];
        }
        let exe = std::fs::canonicalize(&self.program).unwrap_or_else(|_| self.program.clone());
        let Some(dir) = exe.parent() else {
            return vec![];
        };
        vec![
            dir.join("../share/OrcaSlicer/profiles"),
            dir.join("resources/profiles"),
            dir.join("../Resources/profiles"),
        ]
    }
}

/// One candidate looked at during discovery.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct CandidateReport {
    pub kind: LaunchKind,
    pub how: String,
    /// "OK", or why it was passed over.
    pub outcome: String,
}

/// What discovery found (the API's slicer status).
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct OrcaStatus {
    pub found: bool,
    pub version: Option<String>,
    /// How it was found ("Flatpak (system) com.orcaslicer.OrcaSlicer").
    pub how: Option<String>,
    pub kind: Option<LaunchKind>,
    /// Why no Orca can be used (none found, too old, missing flags).
    pub reason: Option<String>,
    pub min_version: String,
    pub candidates: Vec<CandidateReport>,
    /// RFC 3339.
    pub checked_at: String,
}

impl OrcaStatus {
    pub fn not_found(reason: impl Into<String>, candidates: Vec<CandidateReport>) -> Self {
        Self {
            found: false,
            version: None,
            how: None,
            kind: None,
            reason: Some(reason.into()),
            min_version: MIN_VERSION.to_string(),
            candidates,
            checked_at: chrono::Utc::now().to_rfc3339(),
        }
    }
}

/// What `--help` told about one candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub version: Version,
    /// Flags in [`REQUIRED_FLAGS`] the help text doesn't list.
    pub missing: Vec<String>,
}

/// Version and flags from the help text.
pub fn read_help(help: &str) -> Option<Probe> {
    let version = version::from_help(help)?;
    let missing = REQUIRED_FLAGS
        .iter()
        .filter(|f| {
            !help
                .split(|c: char| c.is_whitespace() || c == ',')
                .any(|w| w == **f)
        })
        .map(|f| (*f).to_owned())
        .collect();
    Some(Probe { version, missing })
}

/// Where discovery looks; [`Env::system`] for the real machine, tests build their own.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub override_path: Option<PathBuf>,
    pub path: Option<OsString>,
    pub home: Option<PathBuf>,
    /// The `flatpak` program, when there is one.
    pub flatpak: Option<PathBuf>,
    /// Extra AppImage folders (besides `~/Applications`, `~/.local/bin`, `/opt`).
    pub appimage_dirs: Vec<PathBuf>,
    /// Default install paths to try (Windows / macOS).
    pub installed: Vec<PathBuf>,
}

impl Env {
    pub fn system(override_path: Option<PathBuf>) -> Self {
        let path = std::env::var_os("PATH");
        let flatpak = find_on_path("flatpak", path.as_deref());
        let mut installed = Vec::new();
        if cfg!(windows) {
            for var in ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"] {
                if let Some(base) = std::env::var_os(var) {
                    let b = PathBuf::from(base);
                    installed.push(b.join("OrcaSlicer").join("orca-slicer.exe"));
                    installed.push(
                        b.join("Programs")
                            .join("OrcaSlicer")
                            .join("orca-slicer.exe"),
                    );
                }
            }
        }
        if cfg!(target_os = "macos") {
            installed.push(PathBuf::from(
                "/Applications/OrcaSlicer.app/Contents/MacOS/OrcaSlicer",
            ));
        }
        Self {
            override_path,
            path,
            home: dirs_home(),
            flatpak,
            appimage_dirs: Vec::new(),
            installed,
        }
    }
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// `name` (or `name.exe` on Windows) in one of the PATH folders.
pub fn find_on_path(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path).find_map(|dir| {
        let names = if cfg!(windows) {
            vec![format!("{name}.exe"), name.to_owned()]
        } else {
            vec![name.to_owned()]
        };
        names.into_iter().map(|n| dir.join(n)).find(|p| p.is_file())
    })
}

fn appimages_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut found: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            p.is_file() && n.contains("orca") && n.ends_with(".appimage")
        })
        .collect();
    // Newest name last → reversed so e.g. 2.5.3 comes before 2.5.0.
    found.sort();
    found.reverse();
    found
}

/// Run a short command, stdout + stderr, with a timeout.
async fn output_of(program: &Path, args: &[OsString]) -> Option<(bool, String)> {
    // Orca writes result.json / 00000.log into its working directory even for
    // `--help`: run it in a throwaway one, not wherever Foreman was started.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let cwd =
        std::env::temp_dir().join(format!("foreman-orca-probe-{}-{nanos}", std::process::id()));
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if std::fs::create_dir_all(&cwd).is_ok() {
        cmd.current_dir(&cwd);
    }
    let out = tokio::time::timeout(PROBE_TIMEOUT, cmd.output()).await;
    let _ = std::fs::remove_dir_all(&cwd);
    let out = out.ok()?.ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), text))
}

/// Every place an Orca might be, in discovery order (cheap: no Orca is run).
pub async fn candidates(env: &Env) -> Vec<Launcher> {
    let mut out: Vec<Launcher> = Vec::new();
    if let Some(p) = &env.override_path {
        out.push(Launcher::new(LaunchKind::Override, p.clone()));
    }
    for name in PATH_NAMES {
        if let Some(p) = find_on_path(name, env.path.as_deref()) {
            if !out.iter().any(|l| l.program == p) {
                out.push(Launcher::new(LaunchKind::Path, p));
            }
        }
    }
    if let Some(fp) = &env.flatpak {
        for (scope, kind) in [
            ("--user", LaunchKind::FlatpakUser),
            ("--system", LaunchKind::FlatpakSystem),
        ] {
            let args: Vec<OsString> = vec![
                "info".into(),
                scope.into(),
                "--show-location".into(),
                FLATPAK_APP.into(),
            ];
            if let Some((true, text)) = output_of(fp, &args).await {
                let loc = text.lines().next().map(str::trim).unwrap_or("");
                let mut l = Launcher::new(kind, fp.clone());
                if !loc.is_empty() {
                    l.flatpak_location = Some(PathBuf::from(loc));
                }
                out.push(l);
            }
        }
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(h) = &env.home {
        dirs.push(h.join("Applications"));
        dirs.push(h.join(".local/bin"));
    }
    dirs.push(PathBuf::from("/opt"));
    dirs.extend(env.appimage_dirs.iter().cloned());
    for d in dirs {
        for p in appimages_in(&d) {
            out.push(Launcher::new(LaunchKind::AppImage, p));
        }
    }
    if let Some(h) = &env.home {
        let p = h.join(".local/bin/orca-slicer");
        if p.is_file() && !out.iter().any(|l| l.program == p) {
            out.push(Launcher::new(LaunchKind::Path, p));
        }
    }
    for p in &env.installed {
        if p.is_file() {
            out.push(Launcher::new(LaunchKind::Installed, p.clone()));
        }
    }
    out
}

/// Run `--help` and read version and flags.
pub async fn probe(l: &Launcher) -> Result<Probe, String> {
    let (program, mut args) = l.argv(&[]);
    args.push("--help".into());
    let (_, text) = output_of(&program, &args)
        .await
        .ok_or_else(|| "did not start, or gave no answer within 60 s".to_owned())?;
    read_help(&text).ok_or_else(|| "its --help doesn't name an OrcaSlicer version".to_owned())
}

/// The first usable Orca, and what discovery saw on the way.
pub async fn discover(env: &Env) -> (Option<(Launcher, Probe)>, OrcaStatus) {
    let mut reports: Vec<CandidateReport> = Vec::new();
    for l in candidates(env).await {
        let how = l.describe();
        let outcome = match probe(&l).await {
            Err(e) => e,
            Ok(p) if p.version < MIN_VERSION => {
                format!("version {} is older than {MIN_VERSION}", p.version)
            }
            Ok(p) if !p.missing.is_empty() => {
                format!("version {} lacks {}", p.version, p.missing.join(", "))
            }
            Ok(p) => {
                reports.push(CandidateReport {
                    kind: l.kind,
                    how: how.clone(),
                    outcome: "OK".into(),
                });
                let info = OrcaStatus {
                    found: true,
                    version: Some(p.version.to_string()),
                    how: Some(how),
                    kind: Some(l.kind),
                    reason: None,
                    min_version: MIN_VERSION.to_string(),
                    candidates: reports,
                    checked_at: chrono::Utc::now().to_rfc3339(),
                };
                return (Some((l, p)), info);
            }
        };
        reports.push(CandidateReport {
            kind: l.kind,
            how,
            outcome,
        });
    }
    let reason = if reports.is_empty() {
        format!(
            "No OrcaSlicer found. Install OrcaSlicer {MIN_VERSION} or newer (any way: package, \
             Flatpak, AppImage, installer) or set its path in Settings."
        )
    } else {
        format!(
            "No usable OrcaSlicer: Foreman needs {MIN_VERSION} or newer. See the candidates below."
        )
    };
    (None, OrcaStatus::not_found(reason, reports))
}
