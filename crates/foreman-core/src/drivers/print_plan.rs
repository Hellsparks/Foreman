//! Real progress of a Klipper print. Klipper reports bytes read out of file size, which
//! is neither time nor filament; the print's G-code, read once with `gcode-stats` when
//! the print starts, turns that byte into both.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt as _;
use gcode_stats::{PauseKind, Snapshot, Stats, TimeSource};
use tracing::{info, warn};

use crate::error::AppError;
use crate::events::NextPause;
use crate::library::gcode::MAX_BYTES;
use crate::storage::PrinterStorage;

/// Waits between tries to read the file: a Pi starting a print can be slow to answer.
const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(8)];

/// What is known of the running print's file.
#[derive(Debug, Clone, Default)]
pub(crate) enum PrintPlan {
    /// No print, or its file isn't asked for yet.
    #[default]
    None,
    /// Being read. The number tells this print from a later one of the same file.
    Loading(u64),
    Ready(Arc<Stats>),
    /// It could not be read: Klipper's own byte progress is all there is.
    Failed,
}

/// The parts of a printer status that come from the plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlanStatus {
    pub progress: f64,
    pub layer: Option<u32>,
    pub total_layers: Option<u32>,
    pub remaining_time: Option<u32>,
    pub next_pause: Option<NextPause>,
    pub toolchanges: Option<(u32, u32)>,
}

pub(crate) fn status_at(stats: &Stats, position: u64) -> PlanStatus {
    let now = stats.at(position);
    let secs = |s: f64| s.round() as u32;
    // Without the slicer's estimate the times run short: good for a share, not a clock.
    let clock = stats.time_source != TimeSource::MoveSpeeds;
    PlanStatus {
        progress: now.time_progress,
        layer: now.layer.map(|l| l as u32 + 1),
        total_layers: (!stats.layers.is_empty()).then_some(stats.layers.len() as u32),
        remaining_time: clock.then(|| secs(now.seconds_left)),
        next_pause: next_pause(stats, &now).filter(|_| clock),
        toolchanges: (!stats.toolchanges.is_empty())
            .then_some((now.toolchanges_done as u32, stats.toolchanges.len() as u32)),
    }
}

fn next_pause(stats: &Stats, now: &Snapshot) -> Option<NextPause> {
    let next = now.next_pause.as_ref()?;
    let pause = stats.pauses.get(next.index)?;
    Some(NextPause {
        in_secs: next.seconds_left.round() as u32,
        filament_change: pause.kind == PauseKind::FilamentChange,
        colour: pause.colour.clone(),
    })
}

/// Share of its own filament each tool has used by `position`.
pub(crate) fn tool_progress(stats: &Stats, position: u64) -> Vec<f64> {
    stats
        .at(position)
        .tool_mm
        .iter()
        .zip(&stats.tools)
        .map(|(used, tool)| {
            if tool.mm > 0.0 {
                (used / tool.mm).clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect()
}

/// Reads and analyses a file on the printer; None after the last try failed.
pub(crate) async fn load(
    files: &dyn PrinterStorage,
    printer_id: i64,
    path: &str,
) -> Option<Arc<Stats>> {
    let mut waits = RETRY_AFTER.iter();
    loop {
        let e = match read(files, path).await {
            Ok(stats) => {
                info!(
                    printer_id,
                    path,
                    seconds = stats.seconds,
                    mm = stats.mm,
                    layers = stats.layers.len(),
                    "print plan read"
                );
                return Some(Arc::new(stats));
            }
            Err(e) => e,
        };
        let retry = !matches!(e, AppError::NotFound(_) | AppError::InvalidInput(_));
        let Some(wait) = waits.next().filter(|_| retry) else {
            warn!(
                printer_id,
                path, "print plan: {e}; progress stays the printer's own"
            );
            return None;
        };
        tokio::time::sleep(*wait).await;
    }
}

async fn read(files: &dyn PrinterStorage, path: &str) -> Result<Stats, AppError> {
    let (_, mut stream) = files.read_stream(path).await?;
    let mut text = Vec::new();
    while let Some(chunk) = stream.next().await {
        text.extend_from_slice(&chunk?);
        if text.len() as u64 > MAX_BYTES {
            return Err(AppError::InvalidInput(format!(
                "over {} MB, too large to read",
                MAX_BYTES >> 20
            )));
        }
    }
    let stats = tokio::task::spawn_blocking(move || gcode_stats::analyse(&text))
        .await
        .map_err(|e| AppError::Internal(format!("gcode stats: {e}")))?;
    if stats.seconds <= 0.0 {
        return Err(AppError::InvalidInput("no moves in it".into()));
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GCODE: &[u8] = b"; estimated printing time (normal mode) = 10m 0s\nM83\n\
        ;LAYER_CHANGE\nG1 Z0.2 F600\nT0\nG1 X100 E10\nT1\n\
        ; a line long enough for the parser to note where the next one starts\nG1 X200 E5\n\
        ;LAYER_CHANGE\nG1 Z0.4\n;COLOR_CHANGE,T1,#1F8A8A\nM600\nG1 X0 E10\n";

    fn at(needle: &[u8]) -> u64 {
        GCODE
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("in the file") as u64
    }

    #[test]
    fn a_byte_becomes_time_layer_pause_and_toolchanges() {
        let stats = gcode_stats::analyse(GCODE);
        let s = status_at(&stats, at(b"G1 X200"));
        assert_eq!((s.layer, s.total_layers), (Some(1), Some(2)));
        assert_eq!(s.toolchanges, Some((1, 1)));
        assert!(s.progress > 0.2 && s.progress < 0.3, "{}", s.progress);
        let left = s.remaining_time.expect("the slicer's time");
        assert!((420..480).contains(&left), "{left}");
        let pause = s.next_pause.expect("the colour change");
        assert!(pause.filament_change && pause.in_secs < left);
        assert_eq!(pause.colour.as_deref(), Some("#1f8a8a"));
        assert_eq!(status_at(&stats, stats.bytes).next_pause, None);
    }

    #[test]
    fn each_tool_has_its_own_share() {
        let stats = gcode_stats::analyse(GCODE);
        let p = tool_progress(&stats, at(b"G1 Z0.4"));
        assert_eq!(p.len(), 2);
        // T0 is through with all of its filament, T1 with a third.
        assert!((p[0] - 1.0).abs() < 1e-9, "{p:?}");
        assert!((p[1] - 1.0 / 3.0).abs() < 0.05, "{p:?}");
    }

    #[test]
    fn no_clock_without_the_slicers_time() {
        let stats = gcode_stats::analyse(b"M83\nG1 X100 E10 F600\nM600\nG1 X0 E5\n");
        let s = status_at(&stats, 10);
        assert_eq!((s.remaining_time, s.next_pause), (None, None));
    }
}
