/**
 * Where each Calistar distance sits on the bundled diagrams (public/calistar/meas_pts_{m}.svg),
 * and the per-distance state the measure panel shows (docs/08 "Measure interaction").
 * UI only: the maths stays in ./calistarMath.ts.
 *
 * Positions are the centres of the diagram's own labels, in % of the drawing, measured once
 * by rendering each SVG in Chromium (text bounding boxes). `[px, py, qx, qy]`: p is the label
 * the target sits on (upper/right copy), q the matching label at the other end of the span.
 */
import { nominalAt, ROW_KINDS, rowCount, rowStats, type Readings, type RowKind } from "./calistarMath";

type Pos = [number, number, number, number];

// prettier-ignore
const POS: Record<number, Record<string, Pos>> = {
  2: { d10: [86.2, 20.1, 20.4, 86.3], d20: [13.8, 20.6, 79.3, 86.3], xi0: [88.7, 43.6, 11.8, 37.5], xi1: [67.5, 43.6, 33.0, 37.5], xo0: [97.5, 56.1, 3.2, 56.2], xo1: [75.9, 56.1, 24.8, 56.2], yi0: [59.1, 12.8, 60.6, 88.3], yi1: [59.0, 34.1, 60.4, 66.8], yo0: [43.3, 3.6, 43.3, 97.5], yo1: [43.3, 25.3, 43.3, 76.4] },
  3: { d10: [86.9, 20.4, 19.9, 86.1], d11: [76.1, 29.9, 30.1, 75.9], d20: [11.5, 22.5, 77.1, 88.6], d21: [22.8, 31.6, 67.7, 77.6], xi0: [89.4, 47.0, 11.3, 42.2], xi1: [75.1, 47.1, 25.6, 42.2], xi2: [60.7, 47.1, 40.0, 42.2], xo0: [97.5, 59.9, 3.2, 59.9], xo1: [83.1, 58.8, 17.6, 58.9], xo2: [68.8, 58.9, 31.9, 58.7], yi0: [57.6, 12.1, 56.8, 88.3], yi1: [57.4, 26.5, 56.6, 74.0], yi2: [57.4, 40.9, 56.6, 59.7], yo0: [39.9, 3.3, 39.9, 97.5], yo1: [40.8, 17.7, 40.8, 83.2], yo2: [40.7, 32.1, 40.7, 68.9] },
  4: { d10: [86.2, 20.1, 20.4, 86.3], d11: [78.7, 28.2, 28.5, 78.2], d12: [71.2, 35.5, 35.8, 70.7], d20: [13.8, 20.6, 79.3, 86.3], d21: [22.0, 28.6, 71.4, 78.4], d22: [29.4, 36.0, 64.2, 70.8], xi0: [88.9, 47.8, 12.4, 43.2], xi1: [78.5, 47.8, 22.8, 43.2], xi2: [67.9, 47.8, 33.3, 43.2], xi3: [57.3, 47.8, 44.0, 43.2], xo0: [96.7, 55.9, 4.3, 55.6], xo1: [86.2, 55.9, 14.8, 55.6], xo2: [75.6, 55.9, 25.3, 55.6], xo3: [65.0, 55.9, 35.8, 55.6], yi0: [53.9, 13.0, 55.8, 87.6], yi1: [53.9, 23.6, 55.8, 77.1], yi2: [53.8, 34.2, 55.7, 66.5], yi3: [54.3, 43.3, 55.7, 55.8], yo0: [44.1, 4.4, 44.4, 96.8], yo1: [44.1, 14.7, 44.4, 86.4], yo2: [44.1, 25.7, 44.1, 75.8], yo3: [44.1, 36.0, 44.1, 65.2] },
  5: { d10: [86.4, 19.0, 19.1, 86.0], d11: [80.2, 24.7, 25.2, 80.2], d12: [73.9, 31.5, 31.9, 73.4], d13: [67.6, 37.7, 38.0, 67.2], d20: [13.9, 19.0, 80.4, 86.2], d21: [19.6, 25.2, 74.5, 80.2], d22: [26.5, 31.9, 67.8, 73.6], d23: [32.7, 38.1, 61.8, 67.2], xi0: [91.4, 48.0, 9.5, 44.1], xi1: [82.4, 48.0, 18.5, 44.1], xi2: [73.7, 48.0, 27.2, 44.1], xi3: [64.8, 48.0, 36.0, 44.1], xi4: [56.0, 48.0, 44.9, 44.1], xo0: [97.9, 54.6, 2.7, 54.8], xo1: [89.0, 54.6, 11.7, 54.8], xo2: [80.2, 54.6, 20.5, 54.8], xo3: [71.3, 54.5, 29.2, 54.8], xo4: [62.5, 54.6, 38.1, 54.8], yi0: [53.4, 10.0, 54.6, 90.2], yi1: [53.4, 18.9, 54.6, 81.3], yi2: [53.4, 27.8, 54.6, 72.5], yi3: [53.4, 36.6, 54.5, 63.6], yi4: [53.4, 44.2, 54.5, 54.6], yo0: [45.0, 2.7, 45.0, 97.9], yo1: [45.0, 11.6, 45.0, 88.9], yo2: [45.0, 20.2, 45.0, 80.2], yo3: [45.0, 29.4, 45.0, 71.4], yo4: [45.0, 38.1, 45.0, 62.5] },
};

/** One measurable distance: a row kind and its 0-based point index. */
export interface Pt {
  kind: RowKind;
  i: number;
}

export const ptKey = (p: Pt): string => `${p.kind}${p.i}`;

/** Short name as the diagram prints it: X1, x1 inner → "X1"; D2; d2. */
export function ptName(p: Pt): string {
  if (p.kind === "d1") return `D${p.i + 1}`;
  if (p.kind === "d2") return `d${p.i + 1}`;
  return `${p.kind[0].toUpperCase()}${p.i + 1}`;
}

/** "X1 outer", "Y2 inner", "D1", "d2". */
export function ptLabel(p: Pt): string {
  const side = p.kind.endsWith("o") ? " outer" : p.kind.endsWith("i") ? " inner" : "";
  return `${ptName(p)}${side}`;
}

/** The outer/inner partner measured at the same place (none for the diagonals). */
export function partnerOf(p: Pt): Pt | null {
  const map: Partial<Record<RowKind, RowKind>> = { xo: "xi", xi: "xo", yo: "yi", yi: "yo" };
  const k = map[p.kind];
  return k ? { kind: k, i: p.i } : null;
}

/** Every distance of an m-point star, in walking order: X1 outer, X1 inner, X2 …, Y …, D …, d …. */
export function allPoints(m: number): Pt[] {
  const out: Pt[] = [];
  for (const [o, n] of [["xo", "xi"], ["yo", "yi"]] as const)
    for (let i = 0; i < m; i++) out.push({ kind: o, i }, { kind: n, i });
  for (const k of ["d1", "d2"] as const) for (let i = 0; i < rowCount(k, m); i++) out.push({ kind: k, i });
  return out;
}

/** Diagram position of a distance, or null for an unknown size. */
export function posOf(m: number, p: Pt): { x: number; y: number; ox: number; oy: number } | null {
  const v = POS[m]?.[ptKey(p)];
  return v ? { x: v[0], y: v[1], ox: v[2], oy: v[3] } : null;
}

export type PtState = "empty" | "done" | "off";

export interface PtInfo {
  nominal: number;
  /** Mean of the readings; NaN when none. */
  mean: number;
  n: number;
  /** mean − nominal, mm (NaN when none). */
  diff: number;
  state: PtState;
}

/** Over this relative error a reading is flagged (the worksheet's "check the row"). */
export const OFF_LIMIT = 0.03;

export function ptInfo(r: Readings, width: number, m: number, p: Pt): PtInfo {
  const nominal = nominalAt(width, m, p.i);
  const st = rowStats(nominal, r[p.kind]?.[p.i] ?? []);
  const diff = st.mean - nominal;
  const state: PtState = !Number.isFinite(st.mean) ? "empty" : Math.abs(diff) / nominal > OFF_LIMIT ? "off" : "done";
  return { nominal, mean: st.mean, n: st.n, diff, state };
}

/** The next empty distance after `from` (wrapping), or null when all are filled. */
export function nextUnmeasured(r: Readings, width: number, m: number, from: Pt | null): Pt | null {
  const pts = allPoints(m);
  const start = from ? pts.findIndex((p) => p.kind === from.kind && p.i === from.i) : -1;
  for (let k = 1; k <= pts.length; k++) {
    const p = pts[(start + k + pts.length) % pts.length];
    if (ptInfo(r, width, m, p).state === "empty") return p;
  }
  return null;
}

/** Group label for the list view. */
export const KIND_LABEL: Record<RowKind, string> = Object.fromEntries(ROW_KINDS.map((k) => [k.kind, k.label])) as Record<
  RowKind,
  string
>;
