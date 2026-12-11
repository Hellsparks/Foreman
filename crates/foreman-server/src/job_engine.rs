//! Job engine (task 3.6, W7).
//!
//! The scheduler feeds it printer transitions:
//! - **start** (a print begins, sent by Foreman or started on the printer): open a
//!   `job` row with the file's per-tool plan and who reports filament use;
//! - **end** (printing/paused → idle or error): close the row once with how it ended
//!   (`complete` / `cancelled` / `error`, from the firmware's own end state), work
//!   out the grams used, and deduct them from Spoolman when Foreman is the reporter.
//!
//! A job whose file is a swatch (see [`crate::exports::swatch_filament_of`]) carries
//! that filament's id and marks it as printed when it ends `complete`.
//!
//! Deduction runs at most once per job: [`repo::job::claim_deduction`] is a
//! conditional `none → pending` update, the job row survives restarts, and a
//! printer that is still printing after a restart re-attaches to its running job
//! instead of opening a new one.
//!
//! Reporter: `usage_reporter = auto` means Moonraker when its `[spoolman]` link is
//! connected (it reports usage itself), else Foreman. Set per printer.

use chrono::Utc;
use foreman_core::{
    compat::PrinterSnapshot,
    domain::{
        FirmwareKind, Job, JobEnd, JobOutcome, JobTool, OutcomeConfirmed, QueueItem, UsageReporter,
    },
    error::AppError,
    events::{PrintEnd, PrinterState, PrinterStatus, ServerEvent},
    host_spool::FilamentUsage,
    repo::{
        self,
        job::{JobClose, NewJob},
    },
};
use serde_json::json;
use tokio::sync::broadcast;
use tracing::{info, warn};

use crate::scheduler::SchedEnv;

/// Reporter of a job recorded while filament tracking was Off: no deduction.
pub const NO_REPORTER: &str = "none";

/// Reporter of a job whose filament use OctoPrint-Spoolman reports to this
/// Foreman's Spoolman (`filament.usage = host_live`).
pub const OCTOPRINT_REPORTER: &str = "octoprint";

/// Who reports this printer's filament use, given its setting and live link.
/// `host_reports`: the host's Spoolman plugin reports to this Foreman (OctoPrint).
pub fn resolve_reporter(snap: &PrinterSnapshot, host_reports: bool) -> &'static str {
    match (&snap.printer.firmware, snap.printer.usage_reporter) {
        (_, UsageReporter::Foreman) => "foreman",
        // OctoPrint: only when its plugin reports to this Foreman; else Foreman deducts.
        (FirmwareKind::Octoprint, _) if host_reports => OCTOPRINT_REPORTER,
        (FirmwareKind::Octoprint, _) => "foreman",
        // PrusaLink knows nothing about spools: Foreman deducts (doc 11,
        // `foreman_progress`), whatever the setting says.
        (FirmwareKind::Prusalink, _) => "foreman",
        // Marlin knows nothing about spools either: Foreman deducts, counted while
        // it streams (`foreman_stream`) or from SD progress (`foreman_progress`).
        (FirmwareKind::MarlinTcp, _) => "foreman",
        (_, UsageReporter::Moonraker) => "moonraker",
        (_, UsageReporter::Auto) => {
            let linked = snap.printer.firmware == FirmwareKind::Moonraker
                && snap
                    .caps
                    .as_ref()
                    .and_then(|c| c.spoolman_connected)
                    .unwrap_or(false);
            if linked {
                "moonraker"
            } else {
                "foreman"
            }
        }
    }
}

/// `filament.usage` (doc 11) for a job's reporter.
pub fn usage_source(reporter: &str) -> FilamentUsage {
    match reporter {
        "moonraker" | OCTOPRINT_REPORTER => FilamentUsage::HostLive,
        NO_REPORTER => FilamentUsage::None,
        _ => FilamentUsage::ForemanProgress,
    }
}

/// Whether the printer confirmed how the job ended.
pub fn outcome_confirmed(status: &PrinterStatus) -> OutcomeConfirmed {
    match status.print_end {
        _ if status.print_end_guessed => OutcomeConfirmed::Unknown,
        Some(PrintEnd::Complete) => OutcomeConfirmed::Finished,
        Some(PrintEnd::Cancelled | PrintEnd::Error) => OutcomeConfirmed::Failed,
        None if status.state == PrinterState::Error => OutcomeConfirmed::Failed,
        None => OutcomeConfirmed::Unknown,
    }
}

fn emit(bus: &broadcast::Sender<ServerEvent>, printer_id: i64, kind: &str, job_id: i64) {
    let _ = bus.send(ServerEvent::Job {
        printer_id: Some(printer_id),
        payload: json!({ "kind": kind, "job_id": job_id }),
    });
}

/// Open a running job for `printer_id` unless one is already open (a restart or a
/// printer coming back online mid-print re-attaches to it). `file_id` is known when
/// Foreman sent the file; for prints started on the printer only the name is.
pub async fn job_started(
    pool: &sqlx::SqlitePool,
    env: &dyn SchedEnv,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    file_id: Option<i64>,
    file_name: Option<&str>,
    queue_item: Option<&QueueItem>,
) -> Result<Job, AppError> {
    // Fast path: already open and nothing new to add (a restart or a printer coming
    // back online mid-print). The real guarantee is the database's: see below.
    if let Some(j) = repo::job::running_for_printer(pool, printer_id).await? {
        let adds_file = j.file_id.is_none() && (file_id.is_some() || queue_item.is_some());
        let adds_item = j.queue_item_id.is_none() && queue_item.is_some();
        if !adds_file && !adds_item {
            return Ok(j);
        }
    }
    let snap = env
        .snapshots()
        .await
        .into_iter()
        .find(|s| s.printer.id == printer_id);
    let printer_name = match &snap {
        Some(s) => s.printer.name.clone(),
        None => repo::printer::get(pool, printer_id).await?.name,
    };
    let host_reports = env
        .host_spool(printer_id)
        .await
        .is_some_and(|h| h.reports_to_foreman());
    let mut reporter = snap
        .as_ref()
        .map(|s| resolve_reporter(s, host_reports))
        .unwrap_or("foreman");
    let file_id = file_id.or(queue_item.map(|q| q.file_id));
    let meta = match file_id {
        Some(id) => env.file_meta(id).await.ok(),
        None => None,
    };
    // One job tool per filament slot (5.2): a tool, an AMS tray, or one colour of a
    // colour-change print. Files parsed before slots fall back to their tools.
    let mut tools: Vec<JobTool> = meta
        .as_ref()
        .map(|m| {
            if !m.slots.is_empty() {
                return m
                    .slots
                    .iter()
                    .map(|s| JobTool {
                        index: s.index,
                        material: s.material.clone(),
                        colour: s.colour.clone(),
                        // Files that give only a length (plain G-code headers).
                        grams_planned: s.grams.or_else(|| {
                            s.mm.map(|mm| round2(grams_from_mm(mm, s.material.as_deref())))
                        }),
                        grams_used: None,
                        grams_deducted: 0.0,
                        spool_id: s.spool_id,
                        mm_estimate: s.mm,
                    })
                    .collect();
            }
            m.tools
                .iter()
                .map(|t| JobTool {
                    index: t.index,
                    material: t.material.clone(),
                    colour: t.colour.clone(),
                    // Files that give only a length (plain G-code headers).
                    grams_planned: t.grams.or_else(|| {
                        t.mm.map(|mm| round2(grams_from_mm(mm, t.material.as_deref())))
                    }),
                    grams_used: None,
                    grams_deducted: 0.0,
                    spool_id: t.spool_id,
                    mm_estimate: t.mm,
                })
                .collect()
        })
        .unwrap_or_default();
    if env.filament_mode().tracks_spools() {
        // A single-tool file whose preset names a Spoolman spool.
        if let (Some(m), [t]) = (&meta, tools.as_mut_slice()) {
            if t.spool_id.is_none() {
                t.spool_id = m.suggested_spool_id;
            }
        }
        // A project print draws each slot from the project's spool for it.
        if let Some(plate) = queue_item.and_then(|q| q.project_plate_id) {
            match crate::projects::plate_spools(pool).await {
                Ok(map) => {
                    if let Some(m) = map.get(&plate) {
                        for t in tools.iter_mut() {
                            if let Some(sp) = m.get(&t.index) {
                                t.spool_id = Some(*sp);
                            }
                        }
                    }
                }
                Err(e) => warn!(printer_id, "project slot spools: {e}"),
            }
        }
        // Moonraker's [spoolman] link tracks one active spool, so it can't report a
        // job that uses several. Foreman deducts per slot instead, and Moonraker's
        // active spool is released so the same filament isn't counted twice.
        let multi = is_multi_slot(&tools);
        if multi && reporter == "moonraker" {
            reporter = "foreman";
            match env.release_active_spool(printer_id).await {
                Ok(()) => info!(
                    printer_id,
                    "multi-filament job: Foreman deducts per slot; Moonraker active spool released"
                ),
                Err(e) => warn!(
                    printer_id,
                    "multi-filament job: could not release Moonraker's active spool: {e}"
                ),
            }
        }
        // Moonraker's active spool (recorded for history; it reports use itself).
        if let Some(active) = snap
            .as_ref()
            .and_then(|s| s.caps.as_ref())
            .and_then(|c| c.spoolman_spool_id)
            .filter(|_| !multi)
        {
            match tools.first_mut() {
                Some(t) if t.spool_id.is_none() => t.spool_id = Some(active),
                None => tools.push(JobTool {
                    spool_id: Some(active),
                    ..Default::default()
                }),
                _ => {}
            }
        }
        // A Bambu draws each file filament from the slot Send matched it to (same
        // matcher, same trays); the spool assigned in Foreman to that slot is the one
        // deducted from. A slot picked by hand in Send isn't recorded here, so a pick
        // that differs from the matcher's would charge the matcher's slot.
        if let Some(s) = snap
            .as_ref()
            .filter(|s| s.printer.firmware == FirmwareKind::Bambu)
        {
            let trays = s.status.as_ref().map(|st| &st.ams_trays[..]).unwrap_or(&[]);
            assign_bambu_spools(&mut tools, trays, &s.loaded);
        }
        // Spools assigned per tool (OctoPrint: in its Spoolman plugin or in Foreman;
        // PrusaLink: in Foreman) fill the tools the file didn't name a spool for.
        if let Some(s) = snap.as_ref().filter(|s| {
            matches!(
                s.printer.firmware,
                FirmwareKind::Octoprint | FirmwareKind::Prusalink | FirmwareKind::MarlinTcp
            )
        }) {
            for slot in s.loaded.iter().filter(|l| l.spool_id.is_some()) {
                let empty = tools.is_empty();
                match tools.iter_mut().find(|t| t.index == slot.tool) {
                    Some(t) if t.spool_id.is_none() => t.spool_id = slot.spool_id,
                    Some(_) => {}
                    None if empty && slot.tool == 0 => tools.push(JobTool {
                        spool_id: slot.spool_id,
                        ..Default::default()
                    }),
                    None => {}
                }
            }
        }
    } else {
        // Filament tracking is Off: the job keeps the file's grams for history
        // and statistics, names no spool, and nothing is deducted.
        reporter = NO_REPORTER;
        for t in tools.iter_mut() {
            t.spool_id = None;
        }
    }
    let name = file_name
        .map(str::to_owned)
        .or(queue_item.map(|q| q.file_name.clone()))
        .unwrap_or_else(|| "(unknown file)".into());
    let thumb_url = match file_id {
        Some(id) => env.thumb_url(id).await,
        None => None,
    };
    let swatch_filament_id = crate::exports::swatch_filament_of(&name);
    // Marlin streamed by Foreman: the extrusion is counted exactly (`foreman_stream`).
    // A print the printer runs from its SD card (started there, or SD mode) is not.
    let mut usage = usage_source(reporter);
    if usage == FilamentUsage::ForemanProgress {
        if let Some(s) = snap
            .as_ref()
            .filter(|s| s.printer.firmware == FirmwareKind::MarlinTcp)
        {
            let streaming = s.status.as_ref().is_some_and(|st| st.streamed_by_foreman);
            let sent_to_stream =
                file_id.is_some() && foreman_core::host_spool::marlin_streams(&s.printer);
            if streaming || sent_to_stream {
                usage = FilamentUsage::ForemanStream;
            }
        }
    }
    let (job, created) = repo::job::open_exclusive(
        pool,
        &NewJob {
            printer_id,
            printer_name,
            file_id,
            file_name: name,
            queue_item_id: queue_item.map(|q| q.id),
            usage_reporter: reporter.into(),
            tools,
            thumb_url,
            swatch_filament_id,
            usage_source: Some(usage.as_str().into()),
        },
    )
    .await?;
    if !created {
        // The other path opened it first (or won the race): we attached to its job.
        info!(
            job = job.id,
            printer_id, "attached to the printer's open job"
        );
        return Ok(job);
    }
    info!(job = job.id, printer_id, file = %job.file_name, reporter, "job started");
    emit(bus, printer_id, "started", job.id);
    Ok(job)
}

/// More than one slot prints (unknown use counts as printing).
pub fn is_multi_slot(tools: &[JobTool]) -> bool {
    tools
        .iter()
        .filter(|t| t.grams_planned.map(|g| g > 0.0).unwrap_or(true))
        .count()
        > 1
}

/// How the print ended: the firmware's own end state when it reports one, else
/// idle = complete and error = error.
pub fn end_of(status: &PrinterStatus) -> JobEnd {
    match status.print_end {
        Some(PrintEnd::Complete) => JobEnd::Complete,
        Some(PrintEnd::Cancelled) => JobEnd::Cancelled,
        Some(PrintEnd::Error) => JobEnd::Error,
        None if status.state == PrinterState::Error => JobEnd::Error,
        None => JobEnd::Complete,
    }
}

/// Share of the planned filament this print used (1.0 for a full print).
fn used_fraction(end: JobEnd, status: &PrinterStatus, planned_mm: Option<f64>) -> f64 {
    if end == JobEnd::Complete {
        return 1.0;
    }
    let by_mm = status
        .filament_used_mm
        .zip(planned_mm)
        .filter(|(_, p)| *p > 0.0)
        .map(|(u, p)| u / p);
    by_mm.or(status.progress).unwrap_or(0.0).clamp(0.0, 1.0)
}

/// Close the printer's running job and deduct filament once. Returns the job (or
/// None when no job was running).
pub async fn job_ended(
    pool: &sqlx::SqlitePool,
    env: &dyn SchedEnv,
    bus: &broadcast::Sender<ServerEvent>,
    printer_id: i64,
    status: &PrinterStatus,
) -> Result<Option<Job>, AppError> {
    let Some(job) = repo::job::running_for_printer(pool, printer_id).await? else {
        return Ok(None);
    };
    let end = end_of(status);
    let planned_mm = match job.file_id {
        Some(id) => env
            .file_meta(id)
            .await
            .ok()
            .map(|m| m.tools.iter().filter_map(|t| t.mm).sum::<f64>()),
        None => None,
    };
    // The end status may carry no progress (OctoPrint after a cancel): the last
    // progress the printer confirmed on this job stands in.
    let mut seen = status.clone();
    if seen.progress.is_none() {
        seen.progress = job.progress_confirmed;
    }
    let frac = used_fraction(end, &seen, planned_mm);
    // Streamed by Foreman: what each tool extruded, counted from the acknowledged
    // lines, replaces estimate × progress (whatever the end).
    let measured = (job.usage_source.as_deref() == Some(FilamentUsage::ForemanStream.as_str())
        && !status.tool_used_mm.is_empty())
    .then_some(&status.tool_used_mm);
    let tools: Vec<JobTool> = job
        .tools
        .iter()
        .cloned()
        .map(|mut t| {
            // No plan from the file: the host's own estimate for this tool.
            if t.grams_planned.is_none() {
                t.grams_planned = t
                    .mm_estimate
                    .map(|mm| round2(grams_from_mm(mm, t.material.as_deref())));
            }
            t.grams_used = match measured {
                Some(mm) => Some(round2(grams_from_mm(
                    mm.get(t.index as usize).copied().unwrap_or(0.0),
                    t.material.as_deref(),
                ))),
                None => t.grams_planned.map(|g| round2(g * frac)),
            };
            t
        })
        .collect();
    let duration_secs = chrono::DateTime::parse_from_rfc3339(&job.started_at)
        .ok()
        .map(|s| (Utc::now() - s.with_timezone(&Utc)).num_seconds().max(0));
    let (outcome, error) = match end {
        JobEnd::Cancelled => (Some(JobOutcome::Cancelled), None),
        JobEnd::Error => (
            Some(JobOutcome::Failed),
            Some(
                status
                    .print_message
                    .clone()
                    .unwrap_or_else(|| "printer reported an error".into()),
            ),
        ),
        _ => (None, None),
    };
    let closed = repo::job::close(
        pool,
        job.id,
        &JobClose {
            end,
            duration_secs,
            error,
            outcome,
            tools: tools.clone(),
            progress_confirmed: status.progress.map(|p| p.clamp(0.0, 1.0)),
            outcome_confirmed: Some(outcome_confirmed(status)),
        },
    )
    .await?;
    if !closed {
        return Ok(Some(repo::job::get(pool, job.id).await?));
    }
    info!(
        job = job.id,
        printer_id,
        end = end.as_str(),
        frac,
        "job ended"
    );
    // A swatch that printed through marks its filament. Before the deduction, so
    // clients reloading on the spool event already see it.
    if let (JobEnd::Complete, Some(filament)) = (end, job.swatch_filament_id) {
        match env.mark_swatch_printed(filament).await {
            Ok(()) => info!(job = job.id, filament, "swatch printed"),
            Err(e) => warn!(
                job = job.id,
                filament, "could not mark the swatch printed: {e}"
            ),
        }
    }
    deduct_once(pool, env, job.id, &job.usage_reporter, tools).await?;
    // Maintenance counters accrue from the job just closed.
    if let Err(e) = crate::maintenance::evaluate_printer(pool, bus, printer_id).await {
        warn!(printer_id, "maintenance evaluate: {e}");
    }
    emit(bus, printer_id, "ended", job.id);
    Ok(Some(repo::job::get(pool, job.id).await?))
}

/// Deduct the job's used grams from its spools, at most once per job.
pub async fn deduct_once(
    pool: &sqlx::SqlitePool,
    env: &dyn SchedEnv,
    job_id: i64,
    reporter: &str,
    mut tools: Vec<JobTool>,
) -> Result<(), AppError> {
    if !repo::job::claim_deduction(pool, job_id).await? {
        info!(
            job = job_id,
            "deduction already claimed; not deducting again"
        );
        return Ok(());
    }
    if reporter == NO_REPORTER {
        info!(job = job_id, "filament tracking off; nothing deducted");
        return repo::job::finish_deduction(pool, job_id, &tools, "skipped").await;
    }
    // OctoPrint-Spoolman reports per tool, so only Moonraker hands multi-slot jobs back.
    if reporter == "moonraker" && is_multi_slot(&tools) {
        // Never left to Moonraker: it tracks one spool. (job_started already
        // switches these to Foreman; this guards rows written before 5.2.)
        warn!(
            job = job_id,
            reporter, "multi-filament job: deducting per slot in Foreman instead"
        );
    } else if reporter != "foreman" {
        info!(
            job = job_id,
            reporter, "filament use reported by the printer; Foreman does not deduct"
        );
        return repo::job::finish_deduction(pool, job_id, &tools, "skipped").await;
    }
    for t in tools.iter_mut() {
        let (Some(spool), Some(g)) = (t.spool_id, t.grams_used) else {
            continue;
        };
        if g <= 0.0 {
            continue;
        }
        match env.deduct(spool, g).await {
            Ok(()) => {
                t.grams_deducted = g;
                info!(
                    job = job_id,
                    spool,
                    grams = g,
                    tool = t.index,
                    "filament deducted"
                );
            }
            Err(e) => warn!(
                job = job_id,
                spool,
                grams = g,
                "filament deduction failed: {e}"
            ),
        }
    }
    repo::job::finish_deduction(pool, job_id, &tools, "done").await
}

/// Grams of 1.75 mm filament for a length, at the material's density (PLA's 1.24
/// g/cm³ when unknown).
pub fn grams_from_mm(mm: f64, material: Option<&str>) -> f64 {
    let density = material
        .and_then(foreman_core::materials::material_info)
        .map(|m| m.density)
        .unwrap_or(1.24);
    let r = 1.75 / 2.0;
    mm * std::f64::consts::PI * r * r / 1000.0 * density
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Name the spool each Bambu job tool draws from: the file filament is matched to a slot
/// the way Send matches it, and the spool assigned to that slot (if any) fills the tool
/// unless the file already named one.
fn assign_bambu_spools(
    tools: &mut [JobTool],
    trays: &[foreman_core::events::AmsTray],
    loaded: &[foreman_core::filament::LoadedSlot],
) {
    let usage: Vec<foreman_core::domain::ToolUsage> = tools
        .iter()
        .filter(|t| t.material.is_some())
        .map(|t| foreman_core::domain::ToolUsage {
            index: t.index,
            material: t.material.clone(),
            colour: t.colour.clone(),
            ..Default::default()
        })
        .collect();
    let Ok(matched) = foreman_core::drivers::bambu_control::match_slots(&usage, trays, &[]) else {
        return;
    };
    for (index, slot) in matched {
        let spool = loaded
            .iter()
            .find(|l| l.tool == slot)
            .and_then(|l| l.spool_id);
        if let (Some(t), Some(sp)) = (tools.iter_mut().find(|t| t.index == index), spool) {
            if t.spool_id.is_none() {
                t.spool_id = Some(sp);
            }
        }
    }
}

#[cfg(test)]
mod bambu_spool_tests {
    use super::*;
    use foreman_core::{events::AmsTray, filament::LoadedSlot};

    fn tray(slot: u32, colour: &str) -> AmsTray {
        AmsTray {
            slot,
            color: Some(colour.into()),
            material: Some("PLA".into()),
            remaining: None,
        }
    }

    fn slot(tool: u32, spool_id: Option<i64>) -> LoadedSlot {
        LoadedSlot {
            printer_id: 4,
            printer_name: "A1".into(),
            tool,
            label: format!("slot {tool}"),
            spool_id,
            spool: None,
            tray: None,
            writable: true,
            read_only_reason: None,
        }
    }

    fn red() -> JobTool {
        JobTool {
            index: 0,
            material: Some("PLA".into()),
            colour: Some("#C52C18".into()),
            ..Default::default()
        }
    }

    #[test]
    fn the_spool_of_the_matched_slot_is_the_one_deducted_from() {
        // The A1's real trays: red PLA sits in slot 2; a spool is assigned there.
        let trays = [
            tray(0, "FFFFFF"),
            tray(1, "0086D6"),
            tray(2, "C12E1E"),
            tray(3, "FF6A13"),
        ];
        let loaded = [slot(0, Some(10)), slot(2, Some(99)), slot(3, None)];
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &trays, &loaded);
        assert_eq!(tools[0].spool_id, Some(99));
    }

    #[test]
    fn no_spool_on_the_slot_or_one_the_file_named_is_left_alone() {
        let trays = [tray(2, "C12E1E")];
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &trays, &[slot(2, None)]);
        assert_eq!(tools[0].spool_id, None);
        let mut tools = vec![JobTool {
            spool_id: Some(5),
            ..red()
        }];
        assign_bambu_spools(&mut tools, &trays, &[slot(2, Some(99))]);
        assert_eq!(tools[0].spool_id, Some(5), "the file's own spool wins");
        // The external holder never matches on its own, so its spool is not charged.
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &[tray(254, "C12E1E")], &[slot(254, Some(7))]);
        assert_eq!(tools[0].spool_id, None);
    }
}
