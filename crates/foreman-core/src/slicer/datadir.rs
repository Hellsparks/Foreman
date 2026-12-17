//! Foreman's private Orca data folder (`<data_dir>/orca`), passed as `--datadir`.
//!
//! - `system/*.opc`: copies of the installed Orca's packed vendor bundles (Orca 2.5
//!   ships its system presets only in this form). Refreshed when the Orca version
//!   changes (`system/.foreman-version`).
//! - `OrcaSlicer.conf`: a minimal file Foreman writes. The owner's own Orca conf holds
//!   printer access codes and is never copied.
//! - `user/default/{machine,process,filament}/`: Foreman's overlay presets and the
//!   presets copied from the owner's Orca or uploaded (`imported-presets.json` tells
//!   them apart). Orca resolves `inherits` only for presets it loaded as user
//!   presets, and with no one signed in it loads only `user/default/`
//!   (docs/orca-probe.md).
//!
//! Foreman never writes to the owner's Orca folders.

use std::{
    fs,
    path::{Path, PathBuf},
};

use tracing::info;

use super::presets::PresetKind;
use crate::error::AppError;

const STAMP: &str = ".foreman-version";
/// The user-tree folder Orca loads (no one signed in): every preset Foreman uses.
pub const FOREMAN_USER: &str = "default";

fn io(e: std::io::Error) -> AppError {
    AppError::Internal(format!("orca datadir: {e}"))
}

/// The owner's Orca data folders on this machine (read-only sources), in order.
pub fn owner_orca_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(h) = home {
        out.push(h.join(".var/app/com.orcaslicer.OrcaSlicer/config/OrcaSlicer"));
        out.push(h.join(".config/OrcaSlicer"));
        out.push(h.join("Library/Application Support/OrcaSlicer"));
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(a).join("OrcaSlicer"));
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

fn opc_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("opc")) && p.is_file())
        .collect();
    v.sort();
    v
}

#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn system_dir(&self) -> PathBuf {
        self.root.join("system")
    }

    pub fn user_root(&self) -> PathBuf {
        self.root.join("user")
    }

    /// `user/<who>/<kind>/`.
    pub fn user_dir(&self, who: &str, kind: PresetKind) -> PathBuf {
        self.user_root().join(who).join(kind.dir())
    }

    /// The Orca version the system bundles were copied from, if any.
    pub fn bundled_version(&self) -> Option<String> {
        fs::read_to_string(self.system_dir().join(STAMP))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    pub fn has_bundles(&self) -> bool {
        !opc_files(&self.system_dir()).is_empty()
    }

    /// Make the folder usable for `version`: copy the `.opc` bundles from the first
    /// source folder that has any (install profiles first, then the owner's Orca
    /// `system/` folders), write the minimal conf, create the user folders.
    /// Returns where the bundles came from (None = already current).
    pub fn prepare(&self, version: &str, sources: &[PathBuf]) -> Result<Option<PathBuf>, AppError> {
        for kind in PresetKind::ALL {
            fs::create_dir_all(self.user_dir(FOREMAN_USER, kind)).map_err(io)?;
        }
        self.write_conf()?;
        if self.bundled_version().as_deref() == Some(version) && self.has_bundles() {
            return Ok(None);
        }
        let Some((src, files)) = sources
            .iter()
            .map(|s| (s, opc_files(s)))
            .find(|(_, f)| !f.is_empty())
        else {
            return Err(AppError::NotFound(
                "the installed OrcaSlicer's system profiles (*.opc) were not found; open \
                 OrcaSlicer once so it unpacks them, then re-scan"
                    .into(),
            ));
        };
        let sys = self.system_dir();
        // Fresh copy: bundles a newer Orca dropped must not linger.
        if sys.exists() {
            fs::remove_dir_all(&sys).map_err(io)?;
        }
        fs::create_dir_all(&sys).map_err(io)?;
        for f in &files {
            if let Some(name) = f.file_name() {
                fs::copy(f, sys.join(name)).map_err(io)?;
            }
        }
        fs::write(sys.join(STAMP), version).map_err(io)?;
        info!(from = %src.display(), bundles = files.len(), version, "orca datadir: system profiles copied");
        Ok(Some(src.clone()))
    }

    /// The minimal Orca app config. Orca needs one to exist; Foreman's carries no
    /// printers, accounts or access codes.
    fn write_conf(&self) -> Result<(), AppError> {
        let p = self.root.join("OrcaSlicer.conf");
        if p.exists() {
            return Ok(());
        }
        fs::create_dir_all(&self.root).map_err(io)?;
        fs::write(&p, "{\n\t\"models\": []\n}\n").map_err(io)
    }
}
