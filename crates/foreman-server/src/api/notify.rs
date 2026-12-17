//! Notification rules per printer (the Notification Centre).
//!
//! - `GET /api/notifications` — every printer's rules, the categories and presets
//! - `GET /api/printers/{id}/notifications` — one printer's rules
//! - `PUT /api/printers/{id}/notifications` — `{preset}` or `{levels}` (a partial
//!   map: categories left out keep their level). Open Attention items in a
//!   category that is now off are cleared.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    Json,
};
use foreman_core::{
    domain::FirmwareKind,
    error::AppError,
    events::ServerEvent,
    notify::{self, Category, Level, Preset, PrinterNotify},
    repo,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::spools::{err, ApiErr};
use crate::state::AppState;

/// One preset and the levels it sets.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct NotifyPreset {
    pub preset: Preset,
    pub levels: BTreeMap<Category, Level>,
}

/// One printer's row in the Notification Centre.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PrinterNotifyRow {
    #[ts(type = "number")]
    pub printer_id: i64,
    pub name: String,
    pub firmware: FirmwareKind,
    pub rules: PrinterNotify,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct NotifyOverview {
    pub categories: Vec<Category>,
    pub presets: Vec<NotifyPreset>,
    pub printers: Vec<PrinterNotifyRow>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SetPrinterNotify {
    /// Apply a preset (wins over `levels`).
    #[serde(default)]
    pub preset: Option<Preset>,
    /// Change single categories; the others keep their level.
    #[serde(default)]
    pub levels: Option<BTreeMap<Category, Level>>,
}

pub async fn overview(State(s): State<AppState>) -> Result<Json<NotifyOverview>, ApiErr> {
    let pool = &s.foreman_db.pool;
    let mut printers = Vec::new();
    for p in repo::printer::list(pool).await.map_err(err)? {
        printers.push(PrinterNotifyRow {
            rules: notify::get(pool, p.id).await.map_err(err)?,
            printer_id: p.id,
            name: p.name,
            firmware: p.firmware,
        });
    }
    Ok(Json(NotifyOverview {
        categories: Category::ALL.to_vec(),
        presets: Preset::ALL
            .iter()
            .map(|&preset| NotifyPreset {
                preset,
                levels: preset.levels(),
            })
            .collect(),
        printers,
    }))
}

pub async fn get(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<PrinterNotify>, ApiErr> {
    let pool = &s.foreman_db.pool;
    repo::printer::get(pool, id).await.map_err(err)?;
    Ok(Json(notify::get(pool, id).await.map_err(err)?))
}

pub async fn set(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(b): Json<SetPrinterNotify>,
) -> Result<Json<PrinterNotify>, ApiErr> {
    let pool = &s.foreman_db.pool;
    repo::printer::get(pool, id).await.map_err(err)?;
    let levels = match (b.preset, b.levels) {
        (Some(p), _) => p.levels(),
        (None, Some(changed)) => {
            let mut levels = notify::get(pool, id).await.map_err(err)?.levels;
            levels.extend(changed);
            levels
        }
        (None, None) => {
            return Err(err(AppError::InvalidInput(
                "give a preset or levels".into(),
            )))
        }
    };
    let rules = notify::set(pool, id, levels).await.map_err(err)?;
    // What is off now should not stay in the inbox either.
    for item in repo::attention::list_active(pool).await.map_err(err)? {
        if item.printer_id == Some(id) && rules.level_for_kind(&item.kind) == Level::Off {
            repo::attention::dismiss(pool, item.id).await.map_err(err)?;
            let _ = s.bus_tx.send(ServerEvent::AttentionCleared {
                item_id: item.id,
                printer_id: Some(id),
            });
        }
    }
    Ok(Json(rules))
}
