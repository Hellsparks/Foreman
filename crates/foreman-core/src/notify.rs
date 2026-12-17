//! Per-printer notification rules: what a printer may raise at all.
//!
//! Every Attention kind a printer raises belongs to one [`Category`]. For each
//! printer and category the owner picks a [`Level`]:
//! - `off`: nothing is raised (no Attention item, no push),
//! - `inbox`: an Attention item, never pushed to a phone,
//! - `push`: an Attention item, pushed to devices that have the category on.
//!
//! Kinds outside the categories (an SSH host key that changed, a failed backup,
//! Spoolman hints) are always raised: they are about safety or the server itself.
//!
//! Stored per printer in `setting` as `notify.printer.<id>` (JSON). A printer
//! with nothing stored gets [`Preset::Full`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use ts_rs::TS;

use crate::{error::AppError, repo::setting};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Category {
    /// A print finished and the plate needs clearing.
    PrintDone,
    /// Printer errors, Bambu HMS messages.
    Error,
    /// The printer waits for an answer on its own screen.
    Waiting,
    /// A filament sensor sees no filament.
    Runout,
    /// Disconnected, or switched to another connection path.
    Offline,
    /// Spool identity and usage prompts (AMS slots, which spool is this).
    Filament,
    /// Maintenance tasks that came due.
    Maintenance,
}

impl Category {
    pub const ALL: [Category; 7] = [
        Category::PrintDone,
        Category::Error,
        Category::Waiting,
        Category::Runout,
        Category::Offline,
        Category::Filament,
        Category::Maintenance,
    ];

    /// The category an Attention kind belongs to; None = always raised.
    pub fn of_kind(kind: &str) -> Option<Category> {
        match kind {
            "print_finished" => Some(Category::PrintDone),
            "error" | "hms" => Some(Category::Error),
            "waiting" => Some(Category::Waiting),
            "runout" => Some(Category::Runout),
            "offline" | "path_switched" => Some(Category::Offline),
            k if k.starts_with("ams_") || k.starts_with("usage_") => Some(Category::Filament),
            k if k.starts_with(crate::maintenance::ATTENTION_PREFIX) => Some(Category::Maintenance),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Level {
    Off,
    Inbox,
    Push,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Preset {
    /// Everything; problems that need a hand are pushed.
    Full,
    /// For printers Foreman only watches: errors and finished prints in the
    /// inbox, nothing pushed, the rest off.
    WatchOnly,
    /// Nothing at all.
    Silent,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Full, Preset::WatchOnly, Preset::Silent];

    pub fn level(self, c: Category) -> Level {
        use Category::*;
        match self {
            Preset::Full => match c {
                PrintDone | Error | Waiting | Runout => Level::Push,
                Offline | Filament | Maintenance => Level::Inbox,
            },
            Preset::WatchOnly => match c {
                PrintDone | Error => Level::Inbox,
                _ => Level::Off,
            },
            Preset::Silent => Level::Off,
        }
    }

    pub fn levels(self) -> BTreeMap<Category, Level> {
        Category::ALL.iter().map(|&c| (c, self.level(c))).collect()
    }
}

/// One printer's rules. `preset` is the preset the levels match, or None when
/// the owner changed single categories (custom).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterNotify {
    #[ts(type = "number")]
    pub printer_id: i64,
    pub preset: Option<Preset>,
    pub levels: BTreeMap<Category, Level>,
}

impl PrinterNotify {
    pub fn new(printer_id: i64, mut levels: BTreeMap<Category, Level>) -> Self {
        // Fill in categories a stored entry doesn't have yet (added later) from Full.
        for c in Category::ALL {
            levels.entry(c).or_insert(Preset::Full.level(c));
        }
        let preset = Preset::ALL.into_iter().find(|p| p.levels() == levels);
        Self {
            printer_id,
            preset,
            levels,
        }
    }

    pub fn level(&self, c: Category) -> Level {
        self.levels
            .get(&c)
            .copied()
            .unwrap_or(Preset::Full.level(c))
    }

    /// The level for an Attention kind (kinds outside the categories: push).
    pub fn level_for_kind(&self, kind: &str) -> Level {
        Category::of_kind(kind).map_or(Level::Push, |c| self.level(c))
    }
}

fn key(printer_id: i64) -> String {
    format!("notify.printer.{printer_id}")
}

/// A printer's rules (Full when nothing is stored or the entry is unreadable).
pub async fn get(pool: &SqlitePool, printer_id: i64) -> Result<PrinterNotify, AppError> {
    let stored = setting::get(pool, &key(printer_id)).await?;
    let levels = stored
        .and_then(|s| serde_json::from_str::<BTreeMap<Category, Level>>(&s).ok())
        .unwrap_or_default();
    Ok(PrinterNotify::new(printer_id, levels))
}

/// Store a printer's levels; returns the rules as now stored.
pub async fn set(
    pool: &SqlitePool,
    printer_id: i64,
    levels: BTreeMap<Category, Level>,
) -> Result<PrinterNotify, AppError> {
    let rules = PrinterNotify::new(printer_id, levels);
    let json = serde_json::to_string(&rules.levels)
        .map_err(|e| AppError::Internal(format!("notify rules: {e}")))?;
    setting::set(pool, &key(printer_id), &json).await?;
    Ok(rules)
}

/// Forget a deleted printer's rules.
pub async fn remove(pool: &SqlitePool, printer_id: i64) -> Result<(), AppError> {
    sqlx::query("DELETE FROM setting WHERE key = ?")
        .bind(key(printer_id))
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// The level an Attention kind gets on a printer; system items (no printer)
/// are always pushed.
pub async fn level(
    pool: &SqlitePool,
    printer_id: Option<i64>,
    kind: &str,
) -> Result<Level, AppError> {
    match printer_id {
        Some(id) if Category::of_kind(kind).is_some() => {
            Ok(get(pool, id).await?.level_for_kind(kind))
        }
        _ => Ok(Level::Push),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_categories() {
        assert_eq!(Category::of_kind("offline"), Some(Category::Offline));
        assert_eq!(Category::of_kind("path_switched"), Some(Category::Offline));
        assert_eq!(Category::of_kind("hms"), Some(Category::Error));
        assert_eq!(Category::of_kind("ams_new_spool"), Some(Category::Filament));
        assert_eq!(Category::of_kind("usage_wide"), Some(Category::Filament));
        assert_eq!(
            Category::of_kind("maintenance:7"),
            Some(Category::Maintenance)
        );
        assert_eq!(Category::of_kind("ssh_host_key_changed"), None);
    }

    #[test]
    fn preset_is_recognised_and_custom_is_none() {
        let r = PrinterNotify::new(1, Preset::WatchOnly.levels());
        assert_eq!(r.preset, Some(Preset::WatchOnly));
        let mut l = Preset::WatchOnly.levels();
        l.insert(Category::Runout, Level::Push);
        assert_eq!(PrinterNotify::new(1, l).preset, None);
        // Nothing stored = Full.
        assert_eq!(
            PrinterNotify::new(1, BTreeMap::new()).preset,
            Some(Preset::Full)
        );
    }

    #[tokio::test]
    async fn stored_rules_round_trip_and_gate_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::ForemanDb::connect(&dir.path().join("n.db"))
            .await
            .unwrap();
        let pool = &db.pool;
        assert_eq!(level(pool, Some(3), "offline").await.unwrap(), Level::Inbox);
        set(pool, 3, Preset::WatchOnly.levels()).await.unwrap();
        assert_eq!(level(pool, Some(3), "offline").await.unwrap(), Level::Off);
        assert_eq!(level(pool, Some(3), "ams_which").await.unwrap(), Level::Off);
        assert_eq!(level(pool, Some(3), "hms").await.unwrap(), Level::Inbox);
        // Always-on kinds and system items ignore the rules.
        assert_eq!(
            level(pool, Some(3), "ssh_host_key_changed").await.unwrap(),
            Level::Push
        );
        assert_eq!(level(pool, None, "offline").await.unwrap(), Level::Push);
        // Other printers keep Full.
        assert_eq!(level(pool, Some(4), "runout").await.unwrap(), Level::Push);
        remove(pool, 3).await.unwrap();
        assert_eq!(get(pool, 3).await.unwrap().preset, Some(Preset::Full));
    }
}
