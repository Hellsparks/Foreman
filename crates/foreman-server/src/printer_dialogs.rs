//! Foreman's context for dialogs on a printer's screen (see
//! `driver_manager::DialogContext`). For a Prusa "wrong filament" dialog (code
//! XX805, 13805 on an MK4) the Attention item says what the file asks for, which
//! spool Foreman has on tool 0, and what the printer itself reports loaded. The
//! same snapshot as Send's check is used, so the two can't disagree.

use async_trait::async_trait;
use foreman_core::{compat, events::PrinterStatus, prusa_errors, repo};

use crate::{api::send::build_snapshot_for, driver_manager::DialogContext, state::AppState};

/// Prusa's id for the print-start filament check.
pub const WRONG_FILAMENT: &str = "PRINT_PREVIEW_WRONG_FILAMENT";

pub struct ForemanDialogContext {
    state: AppState,
}

impl ForemanDialogContext {
    pub fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[async_trait]
impl DialogContext for ForemanDialogContext {
    async fn context(&self, printer_id: i64, status: &PrinterStatus) -> Option<String> {
        let code = status.dialog.as_deref()?.code.as_deref()?;
        if prusa_errors::lookup(code)?.id != WRONG_FILAMENT {
            return None;
        }
        let pool = &self.state.foreman_db.pool;
        let job = repo::job::running_for_printer(pool, printer_id)
            .await
            .ok()
            .flatten();
        // The printer's file name, without its folder.
        let on_printer = status
            .filename
            .as_deref()
            .map(|f| f.rsplit('/').next().unwrap_or(f).to_owned());
        let file_name = job.as_ref().map(|j| j.file_name.clone()).or(on_printer);
        // The library file: the job's, else one of the same name.
        let file_id = match job.and_then(|j| j.file_id) {
            Some(id) => Some(id),
            None => match file_name.as_deref() {
                Some(n) => self
                    .state
                    .library
                    .printable(n, 10)
                    .await
                    .ok()
                    .and_then(|hits| hits.into_iter().find(|e| e.name == n))
                    .map(|e| e.id),
                None => None,
            },
        };
        let meta = match file_id {
            Some(id) => self
                .state
                .library
                .details(id)
                .await
                .ok()
                .and_then(|d| d.meta),
            None => None,
        };
        let snap = build_snapshot_for(&self.state, printer_id).await?;
        Some(compat::wrong_filament_context(
            file_name.as_deref(),
            meta.as_ref(),
            &snap,
        ))
    }
}
