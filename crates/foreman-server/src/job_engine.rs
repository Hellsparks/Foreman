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
//! that filament's id. When a job ends `complete`, that filament and every swatch
//! labelled on the plate are marked as printed.
//!
//! Deduction runs at most once per job: [`repo::job::claim_deduction`] is a
//! conditional `none → pending` update, the job row survives restarts, and a
//! printer that is still printing after a restart re-attaches to its running job
//! instead of opening a new one.
//!
//! Reporter: `usage_reporter = auto` means Moonraker when its `[spoolman]` link is
//! connected (it reports usage itself), else Foreman. Set per printer.

use std::collections::BTreeSet;

use chrono::Utc;
use foreman_core::{
    domain::{FirmwareKind, Job, JobEnd, JobOutcome, JobTool, OutcomeConfirmed, QueueItem},
    error::AppError,
    events::{PrintEnd, PrinterState, PrinterStatus, ServerEvent},
    host_spool::{
        decide_reporter, moonraker_link, FilamentUsage, HostSpoolLink, MoonrakerLink,
        ReporterDecision, ReporterFacts,
    },
    repo::{
        self,
        job::{JobClose, NewJob},
    },
    usage::EndFacts,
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

/// The `job.usage_reporter` name for a decided reporter: who tells the spool what was
/// used (`moonraker` / `octoprint` for the host, `foreman`, or `none`).
pub fn reporter_name(usage: FilamentUsage, firmware: Option<&FirmwareKind>) -> &'static str {
    match usage {
        FilamentUsage::HostLive if firmware == Some(&FirmwareKind::Octoprint) => OCTOPRINT_REPORTER,
        FilamentUsage::HostLive => "moonraker",
        FilamentUsage::None => NO_REPORTER,
        _ => "foreman",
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

/// Error text of a job (and its queue item) that ended while nobody watched.
pub const ENDED_UNSEEN: &str = "ended while Foreman wasn't watching; how it ended is unknown";

/// `setting` key: the active spool taken from a printer's Moonraker for the running job
/// (empty: none). In the database, so a restart mid-print doesn't lose it.
fn taken_key(printer_id: i64) -> String {
    format!("usage.taken_spool.{printer_id}")
}

async fn taken_spool(pool: &sqlx::SqlitePool, printer_id: i64) -> Option<i64> {
    repo::setting::get(pool, &taken_key(printer_id))
        .await
        .ok()
        .flatten()
        .and_then(|s| s.parse().ok())
}

/// Foreman counts this job though Moonraker is linked to it: take Moonraker's active
/// spool away for the print, so there is one reporter. False when that failed.
async fn take_spool(
    pool: &sqlx::SqlitePool,
    env: &dyn SchedEnv,
    printer_id: i64,
    active: i64,
) -> bool {
    // Remembered first: a crash in between leaves a spool to give back, never a lost one.
    if let Err(e) = repo::setting::set(pool, &taken_key(printer_id), &active.to_string()).await {
        warn!(printer_id, "remember Moonraker's spool: {e}");
        return false;
    }
    match env.release_active_spool(printer_id).await {
        Ok(()) => {
            info!(
                printer_id,
                spool = active,
                "Foreman counts this job; Moonraker's active spool taken for the print"
            );
            true
        }
        Err(e) => {
            warn!(
                printer_id,
                "could not take Moonraker's active spool, so Moonraker reports this job: {e}"
            );
            let _ = repo::setting::set(pool, &taken_key(printer_id), "").await;
            false
        }
    }
}

/// The job is over: Moonraker gets its spool back, unless another was loaded meanwhile.
async fn give_back_spool(pool: &sqlx::SqlitePool, env: &dyn SchedEnv, printer_id: i64) {
    let Some(spool) = taken_spool(pool, printer_id).await else {
        return;
    };
    let loaded = env
        .snapshots()
        .await
        .into_iter()
        .find(|s| s.printer.id == printer_id)
        .and_then(|s| s.caps)
        .and_then(|c| c.spoolman_spool_id);
    if loaded.is_none() {
        if let Err(e) = env.restore_active_spool(printer_id, spool).await {
            // Kept: the next job still knows it, and its end tries again.
            warn!(
                printer_id,
                spool, "could not give Moonraker its spool back: {e}"
            );
            return;
        }
        info!(printer_id, spool, "Moonraker has its active spool back");
    }
    let _ = repo::setting::set(pool, &taken_key(printer_id), "").await;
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
    let open = repo::job::running_for_printer(pool, printer_id).await?;
    let is_new = open.is_none();
    if let Some(j) = open {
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
    let host_link = env.host_spool(printer_id).await;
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
                        slot: None,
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
                    slot: None,
                    mm_estimate: t.mm,
                })
                .collect()
        })
        .unwrap_or_default();
    // Tools whose grams are only the material's usual weight for the file's length.
    let length_only: Vec<u32> = match &meta {
        Some(m) if !m.slots.is_empty() => m
            .slots
            .iter()
            .filter(|s| s.grams.is_none() && s.mm.is_some())
            .map(|s| s.index)
            .collect(),
        Some(m) => m
            .tools
            .iter()
            .filter(|t| t.grams.is_none() && t.mm.is_some())
            .map(|t| t.index)
            .collect(),
        None => Vec::new(),
    };
    let own = env.own_spoolman().await;
    // Sent "without a spool": tracked as if tracking were Off for this one job.
    let untracked = env.untracked(printer_id);
    if env.filament_mode().tracks_spools() && !untracked {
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
        // job that uses several. Foreman deducts per slot instead (the reporter
        // decision below), and Moonraker's active spool is released so the same
        // filament isn't counted twice.
        let multi = is_multi_slot(&tools);
        // A link to Foreman that is down now still counts: it sends its backlog later.
        let moonraker_reports = snap.as_ref().is_some_and(|s| {
            let caps = s.caps.as_ref();
            s.printer.firmware == FirmwareKind::Moonraker
                && moonraker_link(
                    caps.and_then(|c| c.spoolman_connected),
                    caps.and_then(|c| c.spoolman_url.as_deref()),
                    &own,
                ) != MoonrakerLink::Off
        });
        if multi && moonraker_reports {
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
        // Taken from it for this very print: still the spool that is loaded.
        let taken = taken_spool(pool, printer_id).await;
        if let Some(active) = snap
            .as_ref()
            .and_then(|s| s.caps.as_ref())
            .and_then(|c| c.spoolman_spool_id)
            .or(taken)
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
        // A Bambu draws each file filament from the slot its start command named (the
        // ams_mapping actually sent, a manual pick in Send included). The job stores that
        // slot per tool, and the spool assigned in Foreman to it is the one deducted from.
        // The matcher is never re-run here; a print started on the printer has no
        // recorded mapping and so no spool.
        if let Some(s) = snap
            .as_ref()
            .filter(|s| s.printer.firmware == FirmwareKind::Bambu)
        {
            assign_bambu_spools(&mut tools, &env.sent_slots(printer_id), &s.loaded);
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
        for t in tools.iter_mut() {
            t.spool_id = None;
        }
        // Sent "without a spool" to a Moonraker that counts its active spool here:
        // released, so that spool isn't charged for this job either.
        let counts_active = snap.as_ref().is_some_and(|s| {
            let caps = s.caps.as_ref();
            s.printer.firmware == FirmwareKind::Moonraker
                && caps.and_then(|c| c.spoolman_spool_id).is_some()
                && moonraker_link(
                    caps.and_then(|c| c.spoolman_connected),
                    caps.and_then(|c| c.spoolman_url.as_deref()),
                    &own,
                ) != MoonrakerLink::Off
        });
        if untracked && is_new && counts_active {
            match env.release_active_spool(printer_id).await {
                Ok(()) => info!(
                    printer_id,
                    "printed without a spool: Moonraker active spool released"
                ),
                Err(e) => warn!(
                    printer_id,
                    "printed without a spool: could not release Moonraker's active spool: {e}"
                ),
            }
        }
    }
    // Files that give only a length: weighed as the filament of the spool each tool
    // draws from (its own density and diameter), as reservations and verdicts do.
    for t in tools.iter_mut().filter(|t| length_only.contains(&t.index)) {
        t.grams_planned = match t.mm_estimate {
            Some(mm) => Some(round2(mm * tool_grams_per_mm(env, t).await)),
            None => None,
        };
    }
    let name = file_name
        .map(str::to_owned)
        .or(queue_item.map(|q| q.file_name.clone()))
        .unwrap_or_else(|| "(unknown file)".into());
    let thumb_url = match file_id {
        // A queued plate of a multi-plate file: that plate's picture.
        Some(id) => foreman_core::library::plate_thumb_url(
            env.thumb_url(id).await,
            queue_item.and_then(|q| q.plate),
        ),
        None => None,
    };
    let swatch_filament_id = crate::exports::swatch_filament_of(&name);
    // One reporter per job, decided now and stored on the job; never changed mid-job.
    // Marlin streamed by Foreman counts the extrusion exactly (`foreman_stream`); a
    // print the printer runs from its SD card (started there, or SD mode) does not.
    let (decision, firmware) = match &snap {
        Some(s) => {
            let caps = s.caps.as_ref();
            let streamed = s.printer.firmware == FirmwareKind::MarlinTcp
                && (s.status.as_ref().is_some_and(|st| st.streamed_by_foreman)
                    || (file_id.is_some() && foreman_core::host_spool::marlin_streams(&s.printer)));
            let facts = ReporterFacts {
                firmware: s.printer.firmware.clone(),
                setting: s.printer.usage_reporter,
                tracking: env.filament_mode().tracks_spools() && !untracked,
                moonraker: moonraker_link(
                    caps.and_then(|c| c.spoolman_connected),
                    caps.and_then(|c| c.spoolman_url.as_deref()),
                    &own,
                ),
                octoprint: host_link
                    .as_ref()
                    .map(|h| h.link.clone())
                    .unwrap_or(HostSpoolLink::NoPlugin),
                multi_slot: is_multi_slot(&tools),
                streamed_by_foreman: streamed,
                reports_progress: s.printer.firmware != FirmwareKind::Duet,
            };
            let mut decision = decide_reporter(&facts);
            // Set to "Foreman" with a Moonraker that reports here: Moonraker counts its
            // active spool whatever Foreman's setting says. One reporter per job.
            if is_new
                && facts.firmware == FirmwareKind::Moonraker
                && facts.moonraker == MoonrakerLink::Foreman
                && !facts.multi_slot
                && !matches!(
                    decision.usage,
                    FilamentUsage::HostLive | FilamentUsage::None
                )
            {
                if let Some(active) = caps.and_then(|c| c.spoolman_spool_id) {
                    if !take_spool(pool, env, printer_id, active).await {
                        decision.usage = FilamentUsage::HostLive;
                    }
                }
            }
            (decision, Some(s.printer.firmware.clone()))
        }
        // A printer we have no snapshot of: Foreman counts, as it always did.
        None => (
            ReporterDecision {
                usage: if env.filament_mode().tracks_spools() && !untracked {
                    FilamentUsage::ForemanProgress
                } else {
                    FilamentUsage::None
                },
                point_at_foreman: false,
            },
            None,
        ),
    };
    let usage = decision.usage;
    let reporter = reporter_name(usage, firmware.as_ref());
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
    info!(
        job = job.id,
        printer_id,
        file = %job.file_name,
        reporter,
        usage = usage.as_str(),
        "job started"
    );
    // Moonraker reporting to another Spoolman: ask to point it at Foreman (OctoPrint's
    // item comes from `host_link`). The counted estimate stands in meanwhile.
    if firmware == Some(FirmwareKind::Moonraker) {
        let kind = crate::usage_engine::KIND_POINT_AT_FOREMAN;
        if decision.point_at_foreman {
            let url = snap
                .as_ref()
                .and_then(|s| s.caps.as_ref())
                .and_then(|c| c.spoolman_url.clone())
                .unwrap_or_else(|| "another Spoolman".into());
            let title = format!(
                "{}: Moonraker reports filament to {url} - point it at Foreman ({})",
                job.printer_name,
                own.suggested_url()
            );
            crate::usage_engine::raise(pool, bus, Some(printer_id), kind, &title, None, None).await;
        } else {
            crate::usage_engine::clear(pool, bus, Some(printer_id), kind).await;
        }
    }
    // A print Foreman did not send: recorded, nothing deducted; ask which spool and how much.
    if job.file_id.is_none()
        && matches!(
            usage,
            FilamentUsage::ForemanProgress | FilamentUsage::ForemanStream | FilamentUsage::EndOnly
        )
    {
        crate::usage_engine::ask_attribution(pool, bus, &job).await;
    }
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

/// How far the print got, when the printer says (extruded length against the plan,
/// else its progress).
fn progress_of(status: &PrinterStatus, planned_mm: Option<f64>) -> Option<f64> {
    let by_mm = status
        .filament_used_mm
        .zip(planned_mm)
        .filter(|(_, p)| *p > 0.0)
        .map(|(u, p)| u / p);
    by_mm.or(status.progress).map(|p| p.clamp(0.0, 1.0))
}

/// Share of the planned filament this print used (1.0 for a full print).
fn used_fraction(end: JobEnd, status: &PrinterStatus, planned_mm: Option<f64>) -> f64 {
    if end == JobEnd::Complete {
        return 1.0;
    }
    progress_of(status, planned_mm).unwrap_or(0.0)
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
    let mut tools: Vec<JobTool> = job.tools.clone();
    // Grams counted from the stream, per tool index.
    let mut measured_grams = std::collections::HashMap::new();
    for t in tools.iter_mut() {
        let per_mm = tool_grams_per_mm(env, t).await;
        // No plan from the file: the host's own estimate for this tool.
        if t.grams_planned.is_none() {
            t.grams_planned = t.mm_estimate.map(|mm| round2(mm * per_mm));
        }
        t.grams_used = match measured {
            Some(mm) => {
                let used = mm.get(t.index as usize).copied().unwrap_or(0.0);
                let g = round2(used * per_mm);
                measured_grams.insert(t.index, g);
                Some(g)
            }
            None => {
                let share = match status.tool_progress.get(t.index as usize) {
                    Some(p) if end != JobEnd::Complete => *p,
                    _ => frac,
                };
                t.grams_planned.map(|g| round2(g * share))
            }
        };
    }
    let duration_secs = chrono::DateTime::parse_from_rfc3339(&job.started_at)
        .ok()
        .map(|s| (Utc::now() - s.with_timezone(&Utc)).num_seconds().max(0))
        // Noticed only now, maybe days later: nobody knows how long it ran, and the
        // time until now would count as print hours (maintenance, statistics).
        .filter(|_| status.print_message.as_deref() != Some(ENDED_UNSEEN));
    let (outcome, error) = match end {
        JobEnd::Cancelled => (Some(JobOutcome::Cancelled), None),
        JobEnd::Error => (
            // Nobody saw it end: unrated, for the owner to say.
            (!status.print_end_guessed).then_some(JobOutcome::Failed),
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
    // Swatches that printed through mark their filaments: the one the file is named
    // after and every one labelled on the plate. Before the deduction, so clients
    // reloading on the spool event already see it.
    if end == JobEnd::Complete {
        let mut swatches: BTreeSet<i64> = job.swatch_filament_id.into_iter().collect();
        if let Some(id) = job.file_id {
            swatches.extend(env.swatches_in_file(id).await);
        }
        for filament in swatches {
            match env.mark_swatch_printed(filament).await {
                Ok(()) => info!(job = job.id, filament, "swatch printed"),
                Err(e) => warn!(
                    job = job.id,
                    filament, "could not mark the swatch printed: {e}"
                ),
            }
        }
    }
    // What Foreman deducts is settled from the ledger: exactly once per job and tool.
    let report = crate::usage_engine::EndReport {
        facts: Some(EndFacts {
            usage: crate::usage_engine::usage_of(&job),
            end,
            confirmed: outcome_confirmed(status),
            progress: progress_of(&seen, planned_mm),
            last_progress: job.progress_confirmed,
            measured_grams: None,
        }),
        measured: measured_grams,
        tool_progress: status.tool_progress.clone(),
    };
    let closed_job = repo::job::get(pool, job.id).await?;
    crate::usage_engine::settle_job(pool, env, &closed_job, tools, &report).await?;
    give_back_spool(pool, env, printer_id).await;
    // Maintenance counters accrue from the job just closed.
    if let Err(e) = crate::maintenance::evaluate_printer(pool, bus, printer_id).await {
        warn!(printer_id, "maintenance evaluate: {e}");
    }
    emit(bus, printer_id, "ended", job.id);
    Ok(Some(repo::job::get(pool, job.id).await?))
}

pub use foreman_core::usage::grams_from_mm;

/// Grams per mm of the filament a tool draws: its spool's own density and diameter,
/// else the material's usual density at 1.75 mm.
async fn tool_grams_per_mm(env: &dyn SchedEnv, t: &JobTool) -> f64 {
    let own = match t.spool_id {
        Some(id) => env.spool_grams_per_mm(id).await,
        None => None,
    };
    own.unwrap_or_else(|| grams_from_mm(1.0, t.material.as_deref()))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Record, per Bambu job tool, the slot the start command sent it to (`sent`: file
/// filament index → slot, the `ams_mapping` as sent) and fill the tool's spool from the
/// spool assigned to that slot, unless the file already named one. Nothing is matched
/// here: the mapping is whatever was sent.
fn assign_bambu_spools(
    tools: &mut [JobTool],
    sent: &[(u32, u32)],
    loaded: &[foreman_core::filament::LoadedSlot],
) {
    for &(index, slot) in sent {
        let Some(t) = tools.iter_mut().find(|t| t.index == index) else {
            continue;
        };
        t.slot = Some(slot);
        if t.spool_id.is_none() {
            t.spool_id = loaded
                .iter()
                .find(|l| l.tool == slot)
                .and_then(|l| l.spool_id);
        }
    }
}

#[cfg(test)]
mod bambu_spool_tests {
    use super::*;
    use foreman_core::filament::LoadedSlot;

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
            usage: None,
            usage_label: None,
            usage_hint: None,
            printer_write: None,
            assumed: None,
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

    /// Spools are assigned to slots 0, 2 and 3 (slot 2 holds the matching red PLA).
    fn loaded() -> Vec<LoadedSlot> {
        vec![slot(0, Some(10)), slot(2, Some(99)), slot(3, Some(33))]
    }

    #[test]
    fn the_spool_of_the_slot_that_was_sent_is_charged() {
        // Sent to slot 2 (what the matcher would pick): slot 2's spool.
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &[(0, 2)], &loaded());
        assert_eq!((tools[0].slot, tools[0].spool_id), (Some(2), Some(99)));
    }

    #[test]
    fn a_manual_pick_is_charged_not_the_slot_the_matcher_would_choose() {
        // The matcher would pick slot 2 for this red PLA; Send was told slot 3.
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &[(0, 3)], &loaded());
        assert_eq!((tools[0].slot, tools[0].spool_id), (Some(3), Some(33)));
    }

    #[test]
    fn no_mapping_no_spool_and_a_file_named_spool_wins() {
        // A print started on the printer: nothing was sent, nothing is charged.
        let mut tools = vec![red()];
        assign_bambu_spools(&mut tools, &[], &loaded());
        assert_eq!((tools[0].slot, tools[0].spool_id), (None, None));
        // A slot with no spool assigned.
        assign_bambu_spools(&mut tools, &[(0, 1)], &loaded());
        assert_eq!((tools[0].slot, tools[0].spool_id), (Some(1), None));
        let mut tools = vec![JobTool {
            spool_id: Some(5),
            ..red()
        }];
        assign_bambu_spools(&mut tools, &[(0, 2)], &loaded());
        assert_eq!(tools[0].spool_id, Some(5), "the file's own spool wins");
    }
}
