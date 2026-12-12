/**
 * Fleet cockpit data and actions, shared by the desktop cockpit and the phone
 * cockpit (plan 09 phase C). Every decision comes from cockpitLogic; this hook
 * only loads the sources (queue board, Attention, recent jobs) and runs the
 * actions the logic picked, so both layouts offer the same actions for the
 * same state.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { PrinterWithStatus } from "../api/client";
import { jobs, type Job, type JobOutcome } from "../api/jobs";
import { maintenanceApi } from "../api/maintenance";
import { queue } from "../api/queue";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { useAttention } from "../attention/useAttention";
import { useEventStream } from "../hooks/useEventStream";
import { useQueueBoard } from "../pages/QueueBoard";
import { useToasts } from "../ui";
import {
  actionableNeeds,
  cardVerdict,
  filterCounts,
  justFinished,
  laneOf,
  matchesFilter,
  serviceTaskId,
  statsLine,
  upNext,
  waitingCount,
  type CardActionKind,
  type CardVerdict,
  type FleetFilter,
  type Need,
} from "./cockpitLogic";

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

export interface CockpitRow {
  p: PrinterWithStatus;
  status: PrinterStatus | null;
  state: string;
  slots: LoadedSlot[];
  verdict: CardVerdict;
  needsYou: boolean;
}

export function useCockpit(
  printers: PrinterWithStatus[],
  statusOf: (p: PrinterWithStatus) => PrinterStatus | null,
  slots: LoadedSlot[],
  onLoadSpool: (id: number) => void,
) {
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

  const rows: CockpitRow[] = printers.map((p) => {
    const status = statusOf(p);
    const state = status?.state ?? "offline";
    const lane = laneOf(board, Number(p.id));
    const mine = slots.filter((s) => s.printer_id === Number(p.id));
    const verdict = cardVerdict({
      state,
      connecting: !status,
      waitingAtPrinter: status?.waiting_at_printer ?? false,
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

  return {
    byId,
    needs,
    rows,
    shown,
    counts,
    stats: statsLine(rows),
    filter,
    setFilter,
    busy: busy != null,
    runCard,
    runNeed,
    rate,
    upNext: upNext(board),
    upNextLoaded: board != null,
    finished: justFinished(recent.list),
    finishedLoaded: recent.loaded,
    toasts,
    removeToast,
  };
}
