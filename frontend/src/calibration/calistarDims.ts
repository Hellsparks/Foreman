/**
 * Dimension lines for the active distance(s): between the exact faces the caliper touches
 * (calistarGeometry.ts FACES), drawn caliper-jaw style. All in the diagram's viewBox units.
 */
import { FACES, REF_WIDTH, VIEWBOX } from "./calistarGeometry";
import { nominalAt, type RowKind } from "./calistarMath";
import { ptKey, type Pt } from "./calistarPoints";

type Vec = readonly [number, number];
export type Segment = readonly [number, number, number, number];

export interface DimensionLine {
  key: string;
  side: "outer" | "inner";
  /** The row with focus: drawn thicker. */
  focus: boolean;
  /** The dimension line itself. */
  line: Segment;
  /** One jaw tick per face: starts on the face, crosses the end of the line. */
  ticks: [Segment, Segment];
  label: Vec;
  /** Nominal, mm. */
  text: string;
}

const R = Math.SQRT1_2;
/** The direction each kind is measured along, from face b to face a. */
export const AXIS: Record<RowKind, Vec> = { xo: [1, 0], xi: [1, 0], yo: [0, -1], yi: [0, -1], d1: [R, -R], d2: [-R, -R] };

/** The line sits this far off the faces, the tick runs this far past it (px at REF_WIDTH). */
const OFFSET_PX = 6;
const OVERSHOOT_PX = 5;
/** Label position along the line from face b: the half without chips. */
const LABEL_AT = 0.3;

export function dimensionLine(m: number, width: number, p: Pt, focus: boolean): DimensionLine | null {
  const f = FACES[m]?.[ptKey(p)];
  const vb = VIEWBOX[m];
  if (!f || !vb) return null;
  const px = vb[0] / REF_WIDTH;
  const u = AXIS[p.kind];
  const n: Vec = [-u[1], u[0]];
  const along = (q: Vec) => q[0] * u[0] + q[1] * u[1];
  const across = (q: Vec) => q[0] * n[0] + q[1] * n[1];
  const at = (s: number, c: number): Vec => [s * u[0] + c * n[0], s * u[1] + c * n[1]];
  const a: Vec = [f[0], f[1]];
  const b: Vec = [f[2], f[3]];
  // Offset away from the middle of the star, so outer and inner never share a line.
  const faces = (across(a) + across(b)) / 2;
  const side = faces >= across([vb[0] / 2, vb[1] / 2]) ? 1 : -1;
  const c = faces + side * OFFSET_PX * px;
  const tick = (face: Vec): Segment => {
    const toLine = Math.sign(c - across(face)) || side;
    return [...face, ...at(along(face), c + toLine * OVERSHOOT_PX * px)];
  };
  const sb = along(b);
  return {
    key: ptKey(p),
    side: p.kind.endsWith("i") ? "inner" : "outer",
    focus,
    line: [...at(sb, c), ...at(along(a), c)],
    ticks: [tick(a), tick(b)],
    label: at(sb + (along(a) - sb) * LABEL_AT, c),
    text: nominalAt(width, m, p.i).toFixed(1),
  };
}

/** Lines for the active location (its outer and inner rows); the focused one drawn last. */
export function dimensionLines(m: number, width: number, pts: Pt[], active: Pt): DimensionLine[] {
  return pts
    .map((p) => dimensionLine(m, width, p, p.kind === active.kind && p.i === active.i))
    .filter((d) => d != null)
    .sort((x, y) => Number(x.focus) - Number(y.focus));
}
