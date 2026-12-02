/**
 * Fleet cockpit, desktop (plan 09 phase C, "Fleet cockpit - phase C proposal").
 *
 * Header + filter chips, a "Needs you" strip (Attention items with one concrete
 * action), the printer grid and a right rail (Up next, Just finished). Every
 * action comes from cockpitLogic; data comes from the existing sources (printers,
 * Attention, the queue board, job history), kept live by the websocket.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { api, viaPath, type PrinterWithStatus } from "../api/client";
import { jobs, type Job, type JobOutcome } from "../api/jobs";
import { maintenanceApi } from "../api/maintenance";
import { queue } from "../api/queue";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { attentionSymbol, attentionTone, attentionWord } from "../attention/attentionLogic";
import { useAttention } from "../attention/useAttention";
import { useEventStream } from "../hooks/useEventStream";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { useQueueBoard } from "../pages/QueueBoard";
import {
  EmptyState,
  FilterBar,
  Menu,
  PageHeader,
  ProgressBar,
  StatusChip,
  Swatch,
  ToastStack,
  relTime,
  useToasts,
  type PageAction,
} from "../ui";
import { amsChips, fwLabel, MenuDots, printerMenuItems, statusSymbol, statusTone, statusWord, tempsLine } from "./cardParts";
import {
  actionableNeeds,
  cardVerdict,
  filterCounts,
  justFinished,
  laneOf,
  matchesFilter,
  progressLine,
  serviceTaskId,
  statsLine,
  upNext,
  waitingCount,
  type CardActionKind,
  type CardVerdict,
  type FleetFilter,
  type Need,
} from "./cockpitLogic";
import "./FleetCockpit.css";

const JOB_TOPICS = ["job"];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The newest finished jobs, live from `job` events (same list Jobs History reads). */
function useRecentJobs() {
  const [list, setList] = useState<Job[]>([]);
  const [loaded, setLoaded] = useState(false);
  const load = useCallback(async () => {
    try {
      setList((await jobs.list({ limit: 15 })).jobs);
    } catch (e) {
      console.error("Failed to load jobs:", e);
    } finally {
      setLoaded(true);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onEvent = useCallback(() => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => void load(), 150);
  }, [load]);
  useEventStream(onEvent, JOB_TOPICS);
  useEffect(() => () => void (timer.current && clearTimeout(timer.current)), []);
  const replace = useCallback((j: Job) => setList((prev) => prev.map((x) => (x.id === j.id ? j : x))), []);
  return { list, loaded, replace };
}

interface Props {
  printers: PrinterWithStatus[];
  statusOf: (p: PrinterWithStatus) => PrinterStatus | null;
  slots: LoadedSlot[];
  snapTs: Record<number, number>;
  selectedId: number | null;
  menuFor: number | null;
  addAction: PageAction;
  addPanel: ReactNode;
  onSelect: (id: number) => void;
  onMenuToggle: (id: number) => void;
  onOpenPage: (id: number) => void;
  onLoadSpool: (id: number) => void;
}

export default function FleetCockpit({
  printers,
  statusOf,
  slots,
  snapTs,
  selectedId,
  menuFor,
  addAction,
  addPanel,
  onSelect,
  onMenuToggle,
  onOpenPage,
  onLoadSpool,
}: Props) {
  const { board, load: reloadBoard } = useQueueBoard();
  const attention = useAttention();
  const recent = useRecentJobs();
  const { toasts, addToast, removeToast } = useToasts();
  const [filter, setFilter] = useState<FleetFilter>("all");
  const [busy, setBusy] = useState<string | null>(null);

  const byId = useMemo(() => new Map(printers.map((p) => [Number(p.id), p])), [printers]);
  const featuresOf = useCallback((id: number) => byId.get(id)?.capabilities, [byId]);
  const needs = useMemo(() => actionableNeeds(attention.items, featuresOf), [attention.items, featuresOf]);
  const fleetWaiting = waitingCount(board, null);

  const rows = printers.map((p) => {
    const status = statusOf(p);
    const state = status?.state ?? "offline";
    const lane = laneOf(board, Number(p.id));
    const mine = slots.filter((s) => s.printer_id === Number(p.id));
    const verdict = cardVerdict({
      state,
      features: p.capabilities,
      plateClear: lane?.plate_clear ?? p.plate_clear ?? true,
      autoStart: lane?.auto_start ?? p.auto_start_from_queue ?? false,
      ownWaiting: waitingCount(board, Number(p.id)),
      fleetWaiting,
      slots: mine,
    });
    const needsYou = verdict.action != null || needs.some((n) => n.item.printer_id === Number(p.id));
    return { p, status, state, slots: mine, verdict, needsYou };
  });
  const counts = filterCounts(rows);
  const shown = rows.filter((r) => matchesFilter(r, filter));

  const run = async (key: string, f: () => Promise<string | null>) => {
    setBusy(key);
    try {
      const msg = await f();
      if (msg) addToast(msg);
    } catch (e) {
      addToast(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const runCard = (p: PrinterWithStatus, kind: CardActionKind) => {
    const id = Number(p.id);
    if (kind === "load_spool") return onLoadSpool(id);
    void run(`card-${id}`, async () => {
      if (kind === "plate_cleared") {
        await queue.plateCleared(id);
        await reloadBoard();
        return `Plate cleared on ${p.name}`;
      }
      const r = await queue.startNext(id, {});
      await reloadBoard();
      return r.message;
    });
  };

  const runNeed = (n: Need) => {
    void run(`need-${n.item.id}`, async () => {
      if (n.action.kind === "plate_cleared" && n.item.printer_id != null) {
        await queue.plateCleared(n.item.printer_id);
        await reloadBoard();
      } else if (n.action.kind === "service_done") {
        const task = serviceTaskId(n.item.kind);
        if (task == null) return "Unknown service task";
        await maintenanceApi.done(task, "");
      }
      attention.remove(n.item.id);
      return null;
    });
  };

  const rate = (j: Job, outcome: JobOutcome) => {
    void run(`rate-${j.id}`, async () => {
      recent.replace(await jobs.rate(j.id, outcome));
      return null;
    });
  };

  const chip = (label: string, n: number) => (
    <>
      {label} <span className="cockpit__count">{n}</span>
    </>
  );

  return (
    <div className="cockpit">
      <PageHeader title="Fleet" stats={statsLine(rows)} primary={addAction} />
      <FilterBar
        label="Printer filters"
        filters={[
          {
            kind: "chips",
            key: "show",
            label: "Show",
            value: filter,
            onChange: (v) => setFilter(v as FleetFilter),
            options: [
              ["all", chip("All", counts.all)],
              ["printing", chip("Printing", counts.printing)],
              ["needs", chip("Needs you", counts.needs)],
              ["idle", chip("Idle", counts.idle)],
            ],
          },
        ]}
      />
      {addPanel}

      {needs.length > 0 && (
        <section className="cockpit-needs" aria-label="Needs you">
          <h2 className="cockpit__label">Needs you</h2>
          <ul className="cockpit-needs__list" role="list">
            {needs.map((n) => {
              const printer = n.item.printer_id != null ? byId.get(n.item.printer_id)?.name : undefined;
              return (
                <li key={n.item.id} className="cockpit-needs__row">
                  <StatusChip tone={attentionTone(n.item.kind)} symbol={attentionSymbol(n.item.kind)} word={attentionWord(n.item.kind)} />
                  <span className="cockpit-needs__title">{n.item.title}</span>
                  <span className="cockpit-needs__meta">{[printer, relTime(n.item.created_at)].filter(Boolean).join(" · ")}</span>
                  <button
                    type="button"
                    className="ui-btn ui-btn--primary ui-btn--small"
                    disabled={busy != null}
                    onClick={() => runNeed(n)}
                  >
                    {n.action.label}
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      <div className="cockpit__main">
        <section className="cockpit__grid" aria-label="Printers">
          {shown.length === 0 ? (
            <EmptyState action={{ label: "Show all", onClick: () => setFilter("all") }}>No printers match this filter.</EmptyState>
          ) : (
            shown.map((r) => (
              <CockpitCard
                key={Number(r.p.id)}
                printer={r.p}
                status={r.status}
                state={r.state}
                slots={r.slots}
                verdict={r.verdict}
                busy={busy != null}
                selected={selectedId === Number(r.p.id)}
                menuOpen={menuFor === Number(r.p.id)}
                snapshotTs={snapTs[Number(r.p.id)] ?? 0}
                onAction={(k) => runCard(r.p, k)}
                onSelect={() => onSelect(Number(r.p.id))}
                onMenuToggle={() => onMenuToggle(Number(r.p.id))}
                onOpenPage={() => onOpenPage(Number(r.p.id))}
                onLoadSpool={() => onLoadSpool(Number(r.p.id))}
              />
            ))
          )}
        </section>

        <aside className="cockpit__rail" aria-label="Queue and recent jobs">
          <section className="cockpit-panel" aria-label="Up next">
            <div className="cockpit-panel__head">
              <h2 className="cockpit__label">Up next</h2>
              <Link className="cockpit-panel__link" to="/jobs">
                Open Jobs
              </Link>
            </div>
            <UpNext rows={upNext(board)} loaded={board != null} />
          </section>
          <section className="cockpit-panel" aria-label="Just finished">
            <div className="cockpit-panel__head">
              <h2 className="cockpit__label">Just finished</h2>
              <Link className="cockpit-panel__link" to="/jobs">
                History
              </Link>
            </div>
            <JustFinished jobs={justFinished(recent.list)} loaded={recent.loaded} busy={busy != null} onRate={rate} />
          </section>
        </aside>
      </div>
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </div>
  );
}

// ── Card ─────────────────────────────────────────────────────────────────────

function CockpitCard({
  printer,
  status,
  state,
  slots,
  verdict,
  busy,
  selected,
  menuOpen,
  snapshotTs,
  onAction,
  onSelect,
  onMenuToggle,
  onOpenPage,
  onLoadSpool,
}: {
  printer: PrinterWithStatus;
  status: PrinterStatus | null;
  state: string;
  slots: LoadedSlot[];
  verdict: CardVerdict;
  busy: boolean;
  selected: boolean;
  menuOpen: boolean;
  snapshotTs: number;
  onAction: (k: CardActionKind) => void;
  onSelect: () => void;
  onMenuToggle: () => void;
  onOpenPage: () => void;
  onLoadSpool: () => void;
}) {
  const f = printer.capabilities;
  const offline = state === "offline";
  const pct = status?.progress != null ? Math.round(status.progress * 100) : 0;
  const active = state === "printing" || state === "paused";
  const chips = amsChips(status, printer.firmware, slots);
  const menuItems = printerMenuItems(printer, state, slots, onOpenPage, onLoadSpool);
  const snapshotUrl = useSignedUrl(offline || !f.webcam ? null : api.snapshotPath(Number(printer.id), snapshotTs));
  const noCamera = printer.reach === "cloud" ? "No camera over Bambu Cloud" : "No camera";
  const via = viaPath(printer);
  const path = via ? `via ${via}` : (printer.active_path_name ?? "Direct");
  const job = status?.filename ?? (offline ? "Not reachable" : "No job");
  const progress = active ? progressLine(status) : "";

  return (
    <article
      className={`cockpit-card${selected ? " cockpit-card--selected" : ""}${offline ? " cockpit-card--offline" : ""}`}
      aria-label={printer.name}
    >
      <div className="cockpit-card__cam">
        <Camera url={snapshotUrl} none={noCamera} />
        <span className="cockpit-card__pill">
          <StatusChip tone={statusTone(state)} symbol={statusSymbol(state)} word={statusWord(state)} />
        </span>
        {active && (
          <span className="cockpit-card__bar">
            <ProgressBar value={pct} height={4} label={`${printer.name} progress`} />
          </span>
        )}
      </div>

      <div className="cockpit-card__body">
        <div className="cockpit-card__top">
          <button type="button" className="cockpit-card__name" onClick={onSelect}>
            {printer.name}
          </button>
          <span className="cockpit-card__fw">{fwLabel(printer.firmware)}</span>
        </div>
        <div
          className={`cockpit-card__path${f.watch_only ? " cockpit-card__path--warn" : ""}`}
          title={printer.control_unsupported ?? undefined}
        >
          {f.watch_only ? `${path} · watch-only` : path}
        </div>
        <div className="cockpit-card__job" title={job}>
          {job}
        </div>
        {progress && <div className="cockpit-card__progress">{progress}</div>}
        <div className="cockpit-card__temps">{tempsLine(status)}</div>
        {chips.length > 0 && (
          <div className="cockpit-card__chips">
            {chips.map((c, i) => (
              <span key={i} className="cockpit-card__chip">
                <Swatch kind={c.empty ? "empty" : "solid"} color={c.hex} size={14} />
                {c.label}
              </span>
            ))}
          </div>
        )}
      </div>

      <div className="cockpit-card__foot">
        {verdict.action ? (
          <button
            type="button"
            className="ui-btn ui-btn--primary cockpit-card__primary"
            disabled={busy}
            title={verdict.note}
            onClick={() => verdict.action && onAction(verdict.action.kind)}
          >
            {verdict.action.label}
          </button>
        ) : (
          <span className={`cockpit-card__note${f.watch_only ? " cockpit-card__note--warn" : ""}`}>{verdict.note}</span>
        )}
        <Menu
          label={`Actions for ${printer.name}`}
          open={menuOpen}
          onOpenChange={(o) => o !== menuOpen && onMenuToggle()}
          items={menuItems}
          trigger={(t) => (
            <button {...t} type="button" className="fleet-card__menu-btn" aria-label={`Actions for ${printer.name}`}>
              <MenuDots />
            </button>
          )}
        />
      </div>
    </article>
  );
}

function Camera({ url, none }: { url: string | null; none: string }) {
  const [err, setErr] = useState(false);
  useEffect(() => setErr(false), [url]);
  if (url && !err) return <img src={url} alt="" className="cockpit-card__img" onError={() => setErr(true)} />;
  return <span className="cockpit-card__cam-label">{url ? "No signal" : none}</span>;
}

// ── Rail ─────────────────────────────────────────────────────────────────────

function fmtTime(secs: number | null): string | null {
  if (secs == null) return null;
  const m = Math.round(secs / 60);
  return m < 60 ? `${m} m` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} m`;
}

function UpNext({ rows, loaded }: { rows: ReturnType<typeof upNext>; loaded: boolean }) {
  if (!loaded) return <p className="cockpit-panel__muted">Loading…</p>;
  if (rows.length === 0) return <EmptyState action={{ label: "Add job", to: "/library" }}>Nothing queued.</EmptyState>;
  return (
    <ul className="cockpit-list" role="list">
      {rows.map((r) => (
        <li key={r.id} className="cockpit-list__row">
          <Swatch kind={r.card.colour ? "solid" : "empty"} color={r.card.colour ?? undefined} size={14} />
          <span className="cockpit-list__text">
            <span className="cockpit-list__title" title={r.file}>
              {r.file}
            </span>
            <span className="cockpit-list__meta">
              {[r.where, r.card.material, fmtTime(r.card.print_time_secs)].filter(Boolean).join(" · ")}
            </span>
          </span>
        </li>
      ))}
    </ul>
  );
}

function outcomeText(j: Job): string {
  if (j.outcome === "good") return "✓ Good";
  if (j.outcome === "failed") return "✖ Failed";
  if (j.outcome === "cancelled") return "Cancelled";
  return "Unrated";
}

function JustFinished({
  jobs: list,
  loaded,
  busy,
  onRate,
}: {
  jobs: Job[];
  loaded: boolean;
  busy: boolean;
  onRate: (j: Job, o: JobOutcome) => void;
}) {
  if (!loaded) return <p className="cockpit-panel__muted">Loading…</p>;
  if (list.length === 0) return <EmptyState>No finished jobs yet.</EmptyState>;
  return (
    <ul className="cockpit-list" role="list">
      {list.map((j) => (
        <li key={j.id} className="cockpit-list__row cockpit-list__row--job">
          <span className="cockpit-list__text">
            <span className="cockpit-list__title" title={j.file_name}>
              {j.file_name}
            </span>
            <span className="cockpit-list__meta">
              {[j.printer_name, j.ended_at ? relTime(j.ended_at) : null, outcomeText(j)].filter(Boolean).join(" · ")}
            </span>
          </span>
          {j.outcome !== "cancelled" && (
            <span className="cockpit-rate" role="group" aria-label={`Rate ${j.file_name}`}>
              <button
                type="button"
                className="cockpit-rate__btn"
                aria-pressed={j.outcome === "good"}
                disabled={busy}
                onClick={() => onRate(j, "good")}
              >
                Good
              </button>
              <button
                type="button"
                className="cockpit-rate__btn"
                aria-pressed={j.outcome === "failed"}
                disabled={busy}
                onClick={() => onRate(j, "failed")}
              >
                Failed
              </button>
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}
