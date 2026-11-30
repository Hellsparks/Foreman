/**
 * Calistar worksheet maths, ported from paweller/calistar `worksheet/docs/javascript/
 * calibration.js` (GPL-3.0, commit 5872aca): `setNominals`, `updateSigma`,
 * `calculateDimensionality`, `computeTotalLength`, `calculateSkew`, `updateSkewKlipper`.
 * `extrusion` / `suggestedFlow` are Foreman's own.
 * Pure functions so the page recomputes live.
 */

export type RowKind = "xo" | "xi" | "yo" | "yi" | "d1" | "d2";
export const ROW_KINDS: { kind: RowKind; label: string }[] = [
  { kind: "xo", label: "X outer" },
  { kind: "xi", label: "X inner" },
  { kind: "yo", label: "Y outer" },
  { kind: "yi", label: "Y inner" },
  { kind: "d1", label: "Diagonal D" },
  { kind: "d2", label: "Diagonal d" },
];

/** Typed readings: kind → one row per measure point → up to 3 readings (text). */
export type Readings = Record<RowKind, string[][]>;

/** Nominal of point i (0-based) for a star of width n with m points: `N − N·i/M`. */
export function nominalAt(n: number, m: number, i: number): number {
  return n - (n * i) / m;
}

/** Rows per kind: M for X/Y, M−1 for the diagonals. */
export function rowCount(kind: RowKind, m: number): number {
  return kind === "d1" || kind === "d2" ? m - 1 : m;
}

export function emptyReadings(m: number): Readings {
  const r = {} as Readings;
  for (const { kind } of ROW_KINDS) r[kind] = Array.from({ length: rowCount(kind, m) }, () => ["", "", ""]);
  return r;
}

export function num(text: string): number {
  const t = text.trim().replace(",", ".");
  return t === "" ? NaN : Number(t);
}

export interface Row {
  nominal: number;
  /** Mean of the positive readings; NaN when none. */
  mean: number;
  /** Sample σ (1/(n−1)); 0 with one reading. */
  sigma: number;
  n: number;
}

/** `updateMean` / `updateSigma`: only readings > 0 count. */
export function rowStats(nominal: number, texts: string[]): Row {
  const v = texts.map(num).filter((x) => Number.isFinite(x) && x > 0);
  const n = v.length;
  const mean = n ? v.reduce((a, b) => a + b, 0) / n : NaN;
  const sigma = n > 1 ? Math.sqrt(v.reduce((a, x) => a + (x - mean) ** 2, 0) / (n - 1)) : 0;
  return { nominal, mean, sigma, n };
}

export function rows(r: Readings, kind: RowKind, width: number, m: number): Row[] {
  return (r[kind] ?? []).slice(0, rowCount(kind, m)).map((t, i) => rowStats(nominalAt(width, m, i), t));
}

export interface AxisResult {
  /** Mean relative error; negative = printed small. */
  err: number;
  sigma: number;
  n: number;
}

/** `calculateDimensionality`: mean of (mean − nominal)/nominal over the rows with data. */
export function dimensionality(rs: Row[], caliperErr: number): AxisResult | null {
  let sum = 0, sumsq = 0, n = 0;
  for (const r of rs) {
    if (!Number.isFinite(r.mean)) continue;
    sum += (r.mean - r.nominal) / r.nominal;
    sumsq += (r.sigma ** 2 + caliperErr ** 2) / r.nominal ** 2;
    n++;
  }
  return n ? { err: sum / n, sigma: Math.sqrt(sumsq / (n * n)), n } : null;
}

/**
 * `computeTotalLength`: Σ means / Σ nominals. The worksheet sums every nominal in the
 * group; here only rows that have readings, so a skipped row doesn't bias the ratio.
 */
function totalLength(rs: Row[]): number {
  const used = rs.filter((r) => Number.isFinite(r.mean));
  if (!used.length) return NaN;
  return used.reduce((a, r) => a + r.mean, 0) / used.reduce((a, r) => a + r.nominal, 0);
}

function sig2(rs: Row[], caliperErr: number): number {
  const used = rs.filter((r) => Number.isFinite(r.mean));
  const nom = used.reduce((a, r) => a + r.nominal, 0);
  return (used.reduce((a, r) => a + r.sigma ** 2, 0) + caliperErr ** 2) / (nom * nom);
}

export interface SkewResult {
  /** Angle between X and Y as printed, degrees (90 = square). */
  alpha: number;
  /** alpha − 90: the frame's skew, degrees. */
  skew: number;
  sigma: number;
}

/** `calculateSkew`: needs X outer, Y outer and both diagonals. */
export function skew(r: Readings, width: number, m: number, caliperErr: number): SkewResult | null {
  const xo = rows(r, "xo", width, m), yo = rows(r, "yo", width, m);
  const d1 = rows(r, "d1", width, m), d2 = rows(r, "d2", width, m);
  const p = totalLength(d1), q = totalLength(d2);
  const a = (totalLength(xo) * Math.SQRT2) / 2, b = (totalLength(yo) * Math.SQRT2) / 2;
  if (![p, q, a, b].every(Number.isFinite)) return null;
  const cos = (p * p - q * q) / (4 * a * b);
  if (Math.abs(cos) >= 1) return null;
  const rad = Math.acos(cos);
  const sin = Math.sin(rad);
  const gp = Math.abs(p / (2 * a * b * sin));
  const gq = Math.abs(q / (2 * a * b * sin));
  const ga = Math.abs((p * p - q * q) / (4 * a * a * b * sin));
  const gb = Math.abs((p * p - q * q) / (4 * a * b * b * sin));
  const s =
    Math.sqrt(
      gp * gp * sig2(d1, caliperErr) +
        gq * gq * sig2(d2, caliperErr) +
        ga * ga * (sig2(xo, caliperErr) / 2) +
        gb * gb * (sig2(yo, caliperErr) / 2),
    ) *
    (180 / Math.PI);
  const alpha = (rad * 180) / Math.PI;
  return { alpha, skew: alpha - 90, sigma: s };
}

/**
 * `updateSkewKlipper`: the AC, BD, AD to give SET_SKEW so Klipper corrects the measured
 * angle. `oldDeg` is the correction that was active while the star printed (0 if cleared).
 */
export function klipperSkew(alpha: number, oldDeg = 0): { ac: number; bd: number; ad: number; correctionDeg: number } {
  const total = (oldDeg * Math.PI) / 180 - ((alpha * Math.PI) / 180 - Math.PI / 2);
  const c = Math.cos(total + Math.PI / 2);
  const r5 = (x: number) => Math.round(x * 1e5) / 1e5;
  return {
    ac: r5(Math.sqrt(1e4 - 1e4 * c)),
    bd: r5(Math.sqrt(1e4 + 1e4 * c)),
    ad: r5((Math.SQRT2 / 2) * 100),
    correctionDeg: (total * 180) / Math.PI,
  };
}

/** How many σ a value is from zero, and what the worksheet says about it. */
export function significance(value: number, sigma: number): { sigmas: number; verdict: string; tone: "ok" | "warn" | "muted" } {
  const k = sigma > 0 ? Math.abs(value) / sigma : Infinity;
  if (k < 1) return { sigmas: k, verdict: "within noise: no change needed", tone: "ok" };
  if (k < 2) return { sigmas: k, verdict: "probably noise", tone: "muted" };
  if (k < 3) return { sigmas: k, verdict: "likely real", tone: "warn" };
  return { sigmas: k, verdict: "real: correct it", tone: "warn" };
}

export interface Extrusion {
  /** Per-face extrusion error δ, mm: positive = over-extrusion, negative = under. */
  delta: number;
  sigma: number;
  /** Outer/inner pairs used. */
  pairs: number;
  /** Over / under only when |δ| exceeds its uncertainty. */
  verdict: "over" | "under" | "noise";
}

/**
 * Califlower-style flow readout (not in the Calistar worksheet). Over-extrusion grows
 * every wall by δ per face, so an outer span reads 2δ long and the matching inner span 2δ
 * short: δ = (outer − inner) / 4. Mean over the X and Y points that have both, with the
 * same variance propagation as `dimensionality` (reading σ and caliper error per row).
 */
export function extrusion(r: Readings, width: number, m: number, caliperErr: number): Extrusion | null {
  let sum = 0, sumsq = 0, n = 0;
  for (const [o, i] of [["xo", "xi"], ["yo", "yi"]] as const) {
    const inner = rows(r, i, width, m);
    rows(r, o, width, m).forEach((out, k) => {
      const inn = inner[k];
      if (!inn || !Number.isFinite(out.mean) || !Number.isFinite(inn.mean)) return;
      sum += (out.mean - inn.mean) / 4;
      sumsq += (out.sigma ** 2 + inn.sigma ** 2 + 2 * caliperErr ** 2) / 16;
      n++;
    });
  }
  if (!n) return null;
  const delta = sum / n;
  const sigma = Math.sqrt(sumsq / (n * n));
  const verdict = Math.abs(delta) <= sigma ? "noise" : delta > 0 ? "over" : "under";
  return { delta, sigma, pairs: n, verdict };
}

/**
 * Flow ratio that would bring a wall of line width `w` back to size: current × w / (w + 2δ).
 * An estimate; null when the inputs can't give one.
 */
export function suggestedFlow(current: number, w: number, delta: number): number | null {
  if (!(current > 0) || !(w > 0) || !(w + 2 * delta > 0)) return null;
  return Math.round(((current * w) / (w + 2 * delta)) * 1000) / 1000;
}

/** Rows → API spans (`ShrinkageInput`): X = outer + inner X rows, same for Y. */
export function spans(r: Readings, kind: "x" | "y", width: number, m: number): { nominal: number; readings: number[] }[] {
  const kinds: RowKind[] = kind === "x" ? ["xo", "xi"] : ["yo", "yi"];
  return kinds.flatMap((k) =>
    (r[k] ?? []).slice(0, rowCount(k, m)).flatMap((t, i) => {
      const readings = t.map(num).filter((x) => Number.isFinite(x) && x > 0);
      return readings.length ? [{ nominal: nominalAt(width, m, i), readings }] : [];
    }),
  );
}
