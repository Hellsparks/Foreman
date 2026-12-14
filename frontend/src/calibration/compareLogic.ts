/** Pure helpers for comparing runs and for the trend strip (doc 15). */
import type { ShakeTuneCompared } from "../api/types/ShakeTuneCompared";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import { excerpt, nearest } from "./resonanceLogic";

/** Most runs one chart can still tell apart; the server refuses more. */
export const MAX_COMPARED = 8;

/** Why a run can't be ticked, or null. `kind` is that of the runs already ticked. */
export function blockedReason(run: ShakeTuneRun, picked: ShakeTuneRun[]): string | null {
  if (!run.has_curves) {
    if (run.kind !== "belts" && run.kind !== "shaper_x" && run.kind !== "shaper_y") return "graph only";
    return run.has_raw ? "no curves yet" : "no raw data";
  }
  if (picked.some((p) => p.id === run.id)) return null;
  if (picked.length && picked[0].kind !== run.kind) return "another test";
  return picked.length >= MAX_COMPARED ? "8 picked already" : null;
}

/** A run's line style: kept for as long as it stays in the comparison. */
export function assignSlots(previous: Map<number, number>, ids: number[]): Map<number, number> {
  const next = new Map<number, number>();
  for (const id of ids) {
    const slot = previous.get(id);
    if (slot != null) next.set(id, slot);
  }
  const used = new Set(next.values());
  let free = 0;
  for (const id of ids) {
    if (next.has(id)) continue;
    while (used.has(free)) free++;
    used.add(free);
    next.set(id, free);
  }
  return next;
}

export function legendLabel(run: ShakeTuneRun, printerName: string | null): string {
  const date = new Date(run.ran_at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return [printerName, date, run.tags[0], excerpt(run.note, 40)].filter(Boolean).join(" · ");
}

/** The highest frequency every run reaches, and whether that cuts any of them. */
export function sharedRange(runs: ShakeTuneCompared[]): { max: number; clipped: boolean } {
  const ends = runs.map((r) => r.curves.freqs[r.curves.freqs.length - 1] ?? 0);
  const max = Math.min(...ends);
  return { max, clipped: Math.max(...ends) - max > 2 };
}

export interface Line {
  id: number;
  slot: number;
  /** Second belt of the same run, drawn lighter. */
  second: boolean;
  label: string;
  freqs: number[];
  values: number[];
  peaks: number[];
}

export const BOTH = "both";

/** One line per run (two with both belts), optionally scaled to each line's own top. */
export function linesFor(runs: ShakeTuneCompared[], series: string, slots: Map<number, number>, normalise: boolean): Line[] {
  return runs.flatMap(({ run, curves }) => {
    const chosen = series === BOTH ? curves.series : curves.series.filter((s, i) => (series ? s.label === series : i === 0));
    return chosen.map((s, i) => {
      const top = normalise ? s.psd.reduce((m, v) => Math.max(m, v), 0) || 1 : 1;
      return {
        id: run.id,
        slot: slots.get(run.id) ?? 0,
        second: i > 0,
        label: s.label,
        freqs: curves.freqs,
        values: normalise ? s.psd.map((v) => v / top) : s.psd,
        peaks: s.peaks,
      };
    });
  });
}

/** A line's value at `hz`, or null past its end. */
export function valueAt(line: Line, hz: number): number | null {
  if (!line.freqs.length || hz > line.freqs[line.freqs.length - 1] + 1) return null;
  return line.values[nearest(line.freqs, hz)];
}

/** The baseline of the run's printer and test, if another run with curves is one. */
export function baselineOf(run: ShakeTuneRun, all: ShakeTuneRun[]): ShakeTuneRun | null {
  return all.find((r) => r.id !== run.id && r.is_baseline && r.has_curves && r.printer_id === run.printer_id && r.kind === run.kind) ?? null;
}

/** The newest earlier run of the same printer and test that has curves. */
export function previousOf(run: ShakeTuneRun, all: ShakeTuneRun[]): ShakeTuneRun | null {
  const at = Date.parse(run.ran_at);
  return (
    all
      .filter((r) => r.printer_id === run.printer_id && r.kind === run.kind && r.has_curves && Date.parse(r.ran_at) < at)
      .sort((a, b) => Date.parse(b.ran_at) - Date.parse(a.ran_at))[0] ?? null
  );
}

export interface Point {
  run: ShakeTuneRun;
  at: number;
  value: number;
}

export const similarityOf = (r: ShakeTuneRun) => (r.kind === "belts" ? (r.console.similarity ?? r.metrics.similarity) : null);
export const peakOf = (kind: "shaper_x" | "shaper_y") => (r: ShakeTuneRun) => (r.kind === kind ? r.metrics.peak_hz : null);

/** The runs that have this figure, oldest first. */
export function trendPoints(runs: ShakeTuneRun[], value: (r: ShakeTuneRun) => number | null): Point[] {
  return runs
    .flatMap((run) => {
      const v = value(run);
      return v == null ? [] : [{ run, at: Date.parse(run.ran_at), value: v }];
    })
    .sort((a, b) => a.at - b.at);
}
