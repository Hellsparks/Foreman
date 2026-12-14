/** Pure helpers for the Resonance view (doc 15). */
import type { ShakeTuneKind } from "../api/types/ShakeTuneKind";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";

export const KIND_LABEL: Record<ShakeTuneKind, string> = {
  shaper_x: "Input shaper X",
  shaper_y: "Input shaper Y",
  belts: "Belts",
  vibrations: "Vibrations",
  axes_map: "Axes map",
  static_freq: "Static frequency",
};

const ROLE_LABEL: Record<string, string> = {
  best: "Best shaper",
  performance: "For performance",
  low_vibration: "For low vibrations",
};

export function roleLabel(role: string): string {
  return ROLE_LABEL[role] ?? role;
}

/** The one figure shown for a run in the list; "" when there is none. */
export function keyMetric(run: ShakeTuneRun): string {
  if (run.kind === "shaper_x" || run.kind === "shaper_y") {
    // Foreman's own from the raw data, else what the console said.
    const best = (run.metrics.recommendations.length ? run.metrics : run.console).recommendations[0];
    if (best) return `${best.shaper} @ ${best.freq_hz.toFixed(1)} Hz`;
    return run.metrics.peak_hz != null ? `peak ${run.metrics.peak_hz.toFixed(1)} Hz` : "";
  }
  if (run.kind === "belts") {
    // The printer's own figure when it was captured, else Foreman's.
    const similarity = run.console.similarity ?? run.metrics.similarity;
    return similarity != null ? `${similarity.toFixed(1)} % similar` : "";
  }
  if (run.kind === "vibrations" && run.console.vibration_symmetry != null) {
    return `${run.console.vibration_symmetry.toFixed(1)} % symmetry`;
  }
  return "";
}

export function excerpt(note: string | null, max = 70): string {
  const line = (note ?? "").split("\n")[0].trim();
  return line.length > max ? `${line.slice(0, max - 1).trimEnd()}…` : line;
}

/** Round axis steps (1, 2, 5 × 10ⁿ) covering 0..max. */
export function ticks(max: number, count = 5): number[] {
  if (!(max > 0)) return [0];
  const raw = max / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = mag * ([1, 2, 5, 10].find((m) => m * mag >= raw) ?? 10);
  const out: number[] = [];
  for (let v = 0; v <= max * 1.0001; v += step) out.push(v);
  return out;
}

/** A figure for an axis or readout: 65000 is "65k", 1250000 "1.25M". */
export function compact(v: number): string {
  const [scale, unit] = Math.abs(v) >= 1e6 ? [1e6, "M"] : Math.abs(v) >= 1e3 ? [1e3, "k"] : [1, ""];
  return `${Number((v / scale).toPrecision(3))}${unit}`;
}

/** Index of the frequency closest to `hz` in an ascending list. */
export function nearest(freqs: number[], hz: number): number {
  let lo = 0;
  let hi = freqs.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (freqs[mid] <= hz) lo = mid;
    else hi = mid;
  }
  return hz - freqs[lo] <= freqs[hi] - hz ? lo : hi;
}
