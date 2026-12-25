/**
 * Fleet cockpit (plan 09 phase C): what each card, the "Needs you" strip and the
 * right rail show. Decided here, in one place, from the server's capabilities
 * (`printer.capabilities`), printer state, the queue board and Attention items.
 * No component decides an action on its own.
 */
import type { AttentionItem, PrinterFeatures } from "../api/client";
import type { Job } from "../api/jobs";
import type { GcodeProgress } from "../api/types/GcodeProgress";
import type { QueueBoard, QueueCard, QueueLane } from "../api/queue";
import type { LoadedSlot } from "../api/spools";
import { ATTENTION_PREFIX } from "../api/maintenance";

// ── Card: the one action, or a note ─────────────────────────────────────────

export type CardActionKind = "plate_cleared" | "start_next" | "load_spool";

export interface CardVerdict {
  /** The one primary action when a human must act; null otherwise. */
  action: { kind: CardActionKind; label: string } | null;
  /** Muted line shown when there is no action (and under it when there is). */
  note: string;
}

export interface CardInput {
  /** Live printer state ("idle" | "printing" | "paused" | "error" | "offline"). */
  state: string;
  /** No status yet: Foreman is still connecting (`state` is then "offline"). */
  connecting?: boolean;
  /** The printer waits for an answer on its own screen (PrusaLink ATTENTION). */
  waitingAtPrinter?: boolean;
  features: PrinterFeatures;
  /** The plate gate (queue lane / printer record). */
  plateClear: boolean;
  /** Auto-start from the queue is on. */
  autoStart: boolean;
  /** Jobs waiting in this printer's own lane. */
  ownWaiting: number;
  /** Jobs waiting in the fleet lane (any compatible printer may take them). */
  fleetWaiting: number;
  /** This printer's slots (empty when spools aren't tracked). */
  slots: LoadedSlot[];
}

export const WATCH_ONLY_NOTE = "Watch-only: Foreman can see it, not control it";

export function cardVerdict(i: CardInput): CardVerdict {
  const none = (note: string): CardVerdict => ({ action: null, note });
  // Watch-only printers never show a control button.
  if (i.features.watch_only) return none(WATCH_ONLY_NOTE);
  // Resume and queue starts can't get past a dialog on the printer's screen.
  if (i.waitingAtPrinter && i.state !== "offline") return none("Waiting at the printer - answer on its screen");
  switch (i.state) {
    case "offline":
      return none(i.connecting ? "Connecting: no report yet" : "Offline: not reachable");
    case "printing":
      return none("Printing - nothing needed");
    case "paused":
      return none(i.features.print_control ? "Paused - resume from ⋯" : "Paused");
    case "error":
      return none("Error - check the printer");
  }
  // Idle.
  if (!i.plateClear) {
    return {
      action: { kind: "plate_cleared", label: "Plate cleared" },
      note: i.ownWaiting + i.fleetWaiting > 0 ? "Next job waits for a clear plate" : "Print done - clear the plate",
    };
  }
  const writable = i.slots.filter((s) => s.writable);
  if (i.ownWaiting > 0 && writable.length > 0 && writable.every((s) => s.spool_id == null)) {
    return { action: { kind: "load_spool", label: "Load spool" }, note: "A queued job waits for filament" };
  }
  const waiting = i.ownWaiting + i.fleetWaiting;
  if (waiting > 0 && i.features.send) {
    if (i.autoStart) return none("Idle - takes the next job by itself");
    return { action: { kind: "start_next", label: "Start next" }, note: "Auto-start is off" };
  }
  return none("Idle - nothing queued");
}

// ── Needs you strip: attention items with one concrete action ─────────────────

export type NeedActionKind = "plate_cleared" | "service_done";

export interface Need {
  item: AttentionItem;
  action: { kind: NeedActionKind; label: string };
}

/** The one action an attention item offers here, or null (it stays in the bell only). */
export function needAction(
  item: AttentionItem,
  featuresOf: (printerId: number) => PrinterFeatures | undefined,
): Need["action"] | null {
  if (item.printer_id == null) return null;
  const f = featuresOf(item.printer_id);
  if (!f) return null;
  if (item.kind === "print_finished") {
    return f.watch_only ? null : { kind: "plate_cleared", label: "Plate cleared" };
  }
  if (item.kind.startsWith(ATTENTION_PREFIX)) return { kind: "service_done", label: "Mark done" };
  return null;
}

export function actionableNeeds(
  items: AttentionItem[],
  featuresOf: (printerId: number) => PrinterFeatures | undefined,
): Need[] {
  const out: Need[] = [];
  for (const item of items) {
    const action = needAction(item, featuresOf);
    if (action) out.push({ item, action });
  }
  return out;
}

/** Maintenance task id from a `maintenance:<id>` kind. */
export function serviceTaskId(kind: string): number | null {
  const n = Number(kind.slice(ATTENTION_PREFIX.length));
  return Number.isInteger(n) && n > 0 ? n : null;
}

// ── Filters + stats ─────────────────────────────────────────────────────────

export type FleetFilter = "all" | "printing" | "needs" | "idle";

export interface FilterRow {
  state: string;
  needsYou: boolean;
}

export function matchesFilter(r: FilterRow, f: FleetFilter): boolean {
  switch (f) {
    case "all":
      return true;
    case "printing":
      return r.state === "printing" || r.state === "paused";
    case "needs":
      return r.needsYou;
    case "idle":
      return r.state === "idle" && !r.needsYou;
  }
}

export function filterCounts(rows: FilterRow[]): Record<FleetFilter, number> {
  const n = (f: FleetFilter) => rows.filter((r) => matchesFilter(r, f)).length;
  return { all: rows.length, printing: n("printing"), needs: n("needs"), idle: n("idle") };
}

export function statsLine(rows: FilterRow[]): string {
  const c = filterCounts(rows);
  if (c.all === 0) return "No printers";
  return `${c.all} printer${c.all === 1 ? "" : "s"} · ${c.printing} printing · ${c.needs} need${c.needs === 1 ? "s" : ""} you`;
}

// ── Queue helpers ───────────────────────────────────────────────────────────

const waitingIn = (l: QueueLane | undefined): QueueCard[] =>
  (l?.items ?? []).filter((c) => c.item.status === "waiting");

export function laneOf(board: QueueBoard | null, printerId: number | null): QueueLane | undefined {
  return board?.lanes.find((l) => (l.printer_id == null ? null : Number(l.printer_id)) === printerId);
}

export function waitingCount(board: QueueBoard | null, printerId: number | null): number {
  return waitingIn(laneOf(board, printerId)).length;
}

// ── Right rail ──────────────────────────────────────────────────────────────

export interface UpNextRow {
  id: number;
  file: string;
  /** "Fleet queue" or the printer's name. */
  where: string;
  card: QueueCard;
}

/** Head of the fleet queue (up to 2), then each printer's next job; at most `max`. */
export function upNext(board: QueueBoard | null, max = 5): UpNextRow[] {
  if (!board) return [];
  const row = (c: QueueCard, where: string): UpNextRow => ({
    id: c.item.id,
    file: c.item.plate != null ? `${c.item.file_name} · plate ${c.item.plate}` : c.item.file_name,
    where,
    card: c,
  });
  const fleet = waitingIn(laneOf(board, null)).slice(0, 2).map((c) => row(c, "Fleet queue"));
  const perPrinter = board.lanes
    .filter((l) => l.printer_id != null)
    .flatMap((l) => waitingIn(l).slice(0, 1).map((c) => row(c, l.name)));
  return [...fleet, ...perPrinter].slice(0, max);
}

/** The jobs that ended last (running ones left out), newest end first; at most `max`. */
export function justFinished(list: Job[], max = 5): Job[] {
  const ended = (j: Job) => Date.parse(j.ended_at ?? j.started_at) || 0;
  return list
    .filter((j) => j.end !== "running")
    .sort((a, b) => ended(b) - ended(a))
    .slice(0, max);
}

// ── Card text ───────────────────────────────────────────────────────────────

export function fmtDuration(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return h > 0 ? `${h} h ${m} m` : `${m} m`;
}

/** "42% · layer 120/300 · 1 h 5 m left · swap 10/66 · filament change in 12 m" (parts
 *  the printer reports). */
export function progressLine(s: {
  progress: number | null;
  layer: number | null;
  total_layers: number | null;
  remaining_time: number | null;
  gcode?: Pick<GcodeProgress, "next_pause" | "toolchanges"> | null;
} | null): string {
  if (!s) return "";
  const parts: string[] = [];
  if (s.progress != null) parts.push(`${Math.round(s.progress * 100)}%`);
  if (s.layer != null && s.total_layers) parts.push(`layer ${s.layer}/${s.total_layers}`);
  if (s.remaining_time != null && s.remaining_time > 0) parts.push(`${fmtDuration(s.remaining_time)} left`);
  const { toolchanges, next_pause } = s.gcode ?? {};
  if (toolchanges) parts.push(`swap ${toolchanges[0]}/${toolchanges[1]}`);
  if (next_pause) {
    const what = next_pause.filament_change ? "filament change" : "pause";
    parts.push(next_pause.in_secs < 60 ? `${what} now` : `${what} in ${fmtDuration(next_pause.in_secs)}`);
  }
  return parts.join(" · ");
}
