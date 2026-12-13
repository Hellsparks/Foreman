//! SQLite backup with upstream's file names and rotation
//! (`spoolman/database/database.py`).
//!
//! Rotating discards the oldest restore point, so it is skipped when one happened very
//! recently or the database has not changed: repeated calls must not walk the history away.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use sqlx::AnyPool;
use tokio::{fs, sync::Mutex};

use crate::error::Result;

/// The newest backup; older ones get `.1` … `.5`.
const NAME: &str = "spoolman.db";
const KEEP: u32 = 5;
const MIN_BETWEEN: Duration = Duration::from_secs(5 * 60);

/// When this process last rotated. Holding the lock also keeps backups one at a time.
#[derive(Clone, Debug, Default)]
pub struct Rotation(Arc<Mutex<Option<Instant>>>);

pub struct Backup {
    pub path: PathBuf,
    /// False when an existing backup was kept.
    pub created: bool,
}

pub async fn run(pool: &AnyPool, dir: &Path, rotation: &Rotation) -> Result<Backup> {
    let mut last = rotation.0.lock().await;
    fs::create_dir_all(dir).await?;
    let newest = dir.join(NAME);
    let have_newest = fs::try_exists(&newest).await?;
    let kept = |path: PathBuf| Backup {
        path,
        created: false,
    };
    if have_newest && last.is_some_and(|at| at.elapsed() < MIN_BETWEEN) {
        return Ok(kept(newest));
    }

    // Snapshot first and compare that: under WAL the live file lags behind the database.
    let pending = dir.join(format!("{NAME}.pending"));
    remove_if_present(&pending).await?;
    sqlx::query("VACUUM INTO ?")
        .bind(pending.to_string_lossy().into_owned())
        .execute(pool)
        .await?;
    if have_newest && fs::read(&pending).await? == fs::read(&newest).await? {
        remove_if_present(&pending).await?;
        return Ok(kept(newest));
    }

    let numbered = |n: u32| match n {
        0 => newest.clone(),
        n => dir.join(format!("{NAME}.{n}")),
    };
    remove_if_present(&numbered(KEEP)).await?;
    for n in (0..KEEP).rev() {
        if fs::try_exists(numbered(n)).await? {
            fs::rename(numbered(n), numbered(n + 1)).await?;
        }
    }
    fs::rename(&pending, &newest).await?;
    *last = Some(Instant::now());
    Ok(Backup {
        path: newest,
        created: true,
    })
}

async fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
