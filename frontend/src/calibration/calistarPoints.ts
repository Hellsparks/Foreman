/**
 * The Calistar distances and the per-distance state the measure panel shows (docs/08
 * "Measure interaction"). Where they sit on the diagram: ./calistarGeometry.ts.
 * UI only: the maths stays in ./calistarMath.ts.
 */
import { CHIPS, VIEWBOX } from "./calistarGeometry";
import { nominalAt, ROW_KINDS, rowCount, rowStats, type Readings, type RowKind } from "./calistarMath";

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

/** Chip centre in % of the drawing, or null for an unknown size. */
export function posOf(m: number, p: Pt): { x: number; y: number } | null {
  const at = CHIPS[m]?.[ptKey(p)];
  const vb = VIEWBOX[m];
  return at && vb ? { x: (at[0] / vb[0]) * 100, y: (at[1] / vb[1]) * 100 } : null;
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
