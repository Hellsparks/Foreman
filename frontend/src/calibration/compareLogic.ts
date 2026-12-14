/** Pure helpers for overlaying runs and for the trend strip (doc 15). */
import type { ShakeTuneKind } from "../api/types/ShakeTuneKind";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import type { ShakeTuneRunDetail } from "../api/types/ShakeTuneRunDetail";
import { excerpt, nearest } from "./resonanceLogic";

/** Most runs one chart can still tell apart. */
export const MAX_COMPARED = 8;

/** Runs of one family share a chart: any mix of X and Y, or belts with belts. */
export type Family = "shaper" | "belts";

export function familyOf(kind: ShakeTuneKind): Family | null {
  if (kind === "shaper_x" || kind === "shaper_y") return "shaper";
  return kind === "belts" ? "belts" : null;
}

/** Why a run can't go in the chart, or null. */
export function blockedReason(run: ShakeTuneRun): string | null {
  if (!familyOf(run.kind)) return "graph only";
  if (run.has_curves) return null;
  return run.has_raw ? "no curves yet" : "no raw data";
}

/**
 * The checked runs after `id` is checked or unchecked. Checking a run of the
 * other family starts over with it; past the limit the oldest pick leaves.
 */
export function toggleRun(checked: number[], id: number, on: boolean, runs: ShakeTuneRun[]): number[] {
  if (!on) return checked.filter((c) => c !== id);
  const family = (of: number) => {
    const run = runs.find((r) => r.id === of);
    return run ? familyOf(run.kind) : null;
  };
  const same = checked.filter((c) => c !== id && family(c) === family(id));
  return [...same, id].slice(-MAX_COMPARED);
}

/** What is shown before anything is picked: the newest run of each axis. */
export function defaultRuns(runs: ShakeTuneRun[]): number[] {
  const newest = (kind: ShakeTuneKind) =>
    runs
      .filter((r) => r.kind === kind && !blockedReason(r))
      .sort((a, b) => Date.parse(b.ran_at) - Date.parse(a.ran_at))[0]?.id;
  const shapers = [newest("shaper_x"), newest("shaper_y")].filter((id) => id != null);
  if (shapers.length) return shapers;
  const belts = newest("belts");
  if (belts != null) return [belts];
  return runs.length ? [runs[0].id] : [];
}

/** A run's line style: kept for as long as it stays in the chart. */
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

export function legendLabel(run: ShakeTuneRun): string {
  const date = new Date(run.ran_at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  const axis = run.kind === "shaper_x" ? "X" : run.kind === "shaper_y" ? "Y" : "Belts";
  return [axis, date, run.tags[0], excerpt(run.note, 40)].filter(Boolean).join(" · ");
}

/** The shaper curve names of a shaper run, total first. */
export const TOTAL = "X+Y+Z";

export interface Line {
  id: number;
  slot: number;
  /** How the line is drawn within its run's colour. */
  style: "main" | "part" | "response";
  label: string;
  freqs: number[];
  values: number[];
  peaks: number[];
}

export interface Shown {
  /** Series labels to draw: "X+Y+Z", "X", … or "Belt A", "Belt B". */
  series: Set<string>;
  /** The spectrum as each recommended shaper would leave it. */
  responses: boolean;
  /** Scale every run to its own top. */
  normalise: boolean;
}

const top = (values: number[]) => values.reduce((m, v) => Math.max(m, v), 0) || 1;

/** The lines of the checked runs. */
export function linesFor(details: ShakeTuneRunDetail[], shown: Shown, slots: Map<number, number>): Line[] {
  return details.flatMap(({ run, curves }) => {
    if (!curves?.series.length) return [];
    const belts = run.kind === "belts";
    // A shaper run keeps its proportions; each belt is scaled on its own.
    const total = top(curves.series[0].psd);
    const scale = (values: number[], own: number[]) => {
      if (!shown.normalise) return values;
      const by = belts ? top(own) : total;
      return values.map((v) => v / by);
    };
    const base = { id: run.id, slot: slots.get(run.id) ?? 0, freqs: curves.freqs };
    const lines: Line[] = curves.series
      .map((s, i) => ({ s, i }))
      .filter(({ s }) => shown.series.has(s.label))
      .map(({ s, i }) => ({
        ...base,
        style: i === 0 ? "main" : "part",
        label: s.label,
        values: scale(s.psd, s.psd),
        peaks: i === 0 || belts ? s.peaks : [],
      }));
    if (shown.responses && !belts) {
      const psd = curves.series[0].psd;
      for (const r of run.metrics.recommendations) {
        const response = curves.shapers.find((c) => c.name.toUpperCase() === r.shaper);
        if (!response) continue;
        const filtered = psd.map((v, i) => v * (response.vals[i] ?? 0));
        lines.push({ ...base, style: "response", label: `with ${r.shaper}`, values: scale(filtered, psd), peaks: [] });
      }
    }
    return lines;
  });
}

/** A line's value at `hz`, or null past its end. */
export function valueAt(line: Line, hz: number): number | null {
  if (!line.freqs.length || hz > line.freqs[line.freqs.length - 1] + 1) return null;
  return line.values[nearest(line.freqs, hz)];
}

export interface Point {
  run: ShakeTuneRun;
  at: number;
  value: number;
}

export const similarityOf = (r: ShakeTuneRun) => (r.kind === "belts" ? (r.console.similarity ?? r.metrics.similarity) : null);
export const peakOf = (kind: "shaper_x" | "shaper_y") => (r: ShakeTuneRun) => (r.kind === kind ? r.metrics.peak_hz : null);
/** The frequency of the run's first recommended shaper. */
export const recommendedOf = (kind: "shaper_x" | "shaper_y") => (r: ShakeTuneRun) =>
  r.kind === kind ? (recommendations(r)[0]?.freq_hz ?? null) : null;

/** Foreman's own recommendation from the raw data, else what the console said. */
export function recommendations(run: ShakeTuneRun) {
  return run.metrics.recommendations.length ? run.metrics.recommendations : run.console.recommendations;
}

/** The runs that have this figure, oldest first. */
export function trendPoints(runs: ShakeTuneRun[], value: (r: ShakeTuneRun) => number | null): Point[] {
  return runs
    .flatMap((run) => {
      const v = value(run);
      return v == null ? [] : [{ run, at: Date.parse(run.ran_at), value: v }];
    })
    .sort((a, b) => a.at - b.at);
}
