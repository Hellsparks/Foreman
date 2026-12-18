/**
 * The slicer workspace's pure logic (docs/slicer.md, approved mock "Slicer"):
 * stages, the Common settings (Support / Strength / Adhesion) over Orca keys,
 * overrides and reset, part orientation, the fit check and the printer order.
 * No React, no fetches: everything here is unit-tested.
 */
import type { Ground } from "../api/types/Ground";
import type { MappingView } from "../api/types/MappingView";
import type { PrinterMapping } from "../api/types/PrinterMapping";
import type { SliceJobInfo } from "../api/types/SliceJobInfo";
import type { SuggestedBy } from "../api/types/SuggestedBy";

// ── stages ──────────────────────────────────────────────────────────────────

export type Stage = "prepare" | "slicing" | "result";

/** Where a job's state puts the workspace. */
export function stageOf(job: SliceJobInfo | null): Stage {
  if (!job) return "prepare";
  switch (job.state) {
    case "queued":
    case "slicing":
      return "slicing";
    case "done":
    case "saved":
      return "result";
    default:
      return "prepare";
  }
}

/** Closing in Result with an unsaved slice asks first. */
export function closeNeedsAsk(job: SliceJobInfo | null): boolean {
  return job?.state === "done";
}

// ── setting values ──────────────────────────────────────────────────────────

export type Values = Record<string, unknown>;

/** Orca's stored form: per-extruder lists show their first value; everything is a string. */
export function text(v: unknown): string {
  if (Array.isArray(v)) return v.length ? text(v[0]) : "";
  if (v === true) return "1";
  if (v === false) return "0";
  if (v == null) return "";
  return String(v);
}

export function num(v: unknown): number | null {
  const n = parseFloat(text(v).replace("%", ""));
  return Number.isFinite(n) ? n : null;
}

const truthy = (v: unknown) => text(v) === "1" || text(v).toLowerCase() === "true";

/** The value a slice uses: the override, else the preset's. */
export function effective(base: Values, overrides: Values, key: string): unknown {
  return key in overrides ? overrides[key] : base[key];
}

/**
 * Set several keys at once. A value equal to the preset's drops the override (so
 * "changed" always means "differs from the preset").
 */
export function setValues(base: Values, overrides: Values, next: Values): Values {
  const out = { ...overrides };
  for (const [k, v] of Object.entries(next)) {
    if (k in base && text(base[k]) === text(v)) delete out[k];
    else out[k] = v;
  }
  return out;
}

export function resetKeys(overrides: Values, keys: string[]): Values {
  const out = { ...overrides };
  for (const k of keys) delete out[k];
  return out;
}

// ── Common settings ─────────────────────────────────────────────────────────

export type Tab = "support" | "strength" | "adhesion";
export const TABS: { id: Tab; label: string }[] = [
  { id: "support", label: "Support" },
  { id: "strength", label: "Strength" },
  { id: "adhesion", label: "Adhesion" },
];

export interface Option {
  value: string;
  label: string;
}

interface RowBase {
  id: string;
  tab: Tab;
  label: string;
  /** The Orca keys this row reads and writes. */
  keys: string[];
  /** Hidden when false (e.g. support type while supports are off). */
  visible?: (get: (k: string) => unknown) => boolean;
}

export interface SegRow extends RowBase {
  kind: "seg" | "select";
  options: Option[];
  read: (get: (k: string) => unknown) => string;
  write: (value: string) => Values;
}

export interface StepRow extends RowBase {
  kind: "step";
  key: string;
  step: number;
  min: number;
  max: number;
  unit?: string;
  /** Stored as "15%". */
  percent?: boolean;
}

export type CommonRow = SegRow | StepRow;

const supportsOn = (get: (k: string) => unknown) => truthy(get("enable_support"));

export const COMMON: CommonRow[] = [
  {
    id: "supports",
    tab: "support",
    kind: "seg",
    label: "Supports",
    keys: ["enable_support", "support_on_build_plate_only"],
    options: [
      { value: "off", label: "Off" },
      { value: "plate", label: "Touching build plate only" },
      { value: "everywhere", label: "Everywhere" },
    ],
    read: (get) => (!truthy(get("enable_support")) ? "off" : truthy(get("support_on_build_plate_only")) ? "plate" : "everywhere"),
    write: (v) =>
      v === "off"
        ? { enable_support: "0" }
        : { enable_support: "1", support_on_build_plate_only: v === "plate" ? "1" : "0" },
  },
  {
    id: "support_type",
    tab: "support",
    kind: "seg",
    label: "Support type",
    keys: ["support_type"],
    visible: supportsOn,
    options: [
      { value: "normal", label: "Normal" },
      { value: "tree", label: "Tree" },
    ],
    read: (get) => (text(get("support_type")).startsWith("tree") ? "tree" : "normal"),
    write: (v) => ({ support_type: v === "tree" ? "tree(auto)" : "normal(auto)" }),
  },
  {
    id: "overhang",
    tab: "support",
    kind: "step",
    label: "Overhang angle",
    key: "support_threshold_angle",
    keys: ["support_threshold_angle"],
    visible: supportsOn,
    step: 5,
    min: 0,
    max: 90,
    unit: "°",
  },
  { id: "walls", tab: "strength", kind: "step", label: "Walls", key: "wall_loops", keys: ["wall_loops"], step: 1, min: 1, max: 20 },
  {
    id: "infill",
    tab: "strength",
    kind: "step",
    label: "Infill",
    key: "sparse_infill_density",
    keys: ["sparse_infill_density"],
    step: 5,
    min: 0,
    max: 100,
    unit: "%",
    percent: true,
  },
  {
    id: "pattern",
    tab: "strength",
    kind: "select",
    label: "Infill pattern",
    keys: ["sparse_infill_pattern"],
    options: [
      { value: "grid", label: "Grid" },
      { value: "gyroid", label: "Gyroid" },
      { value: "cubic", label: "Cubic" },
      { value: "lightning", label: "Lightning" },
    ],
    read: (get) => text(get("sparse_infill_pattern")),
    write: (v) => ({ sparse_infill_pattern: v }),
  },
  { id: "top", tab: "strength", kind: "step", label: "Top layers", key: "top_shell_layers", keys: ["top_shell_layers"], step: 1, min: 0, max: 30 },
  { id: "bottom", tab: "strength", kind: "step", label: "Bottom layers", key: "bottom_shell_layers", keys: ["bottom_shell_layers"], step: 1, min: 0, max: 30 },
  {
    id: "brim",
    tab: "adhesion",
    kind: "seg",
    label: "Brim",
    keys: ["brim_type"],
    options: [
      { value: "auto_brim", label: "Auto" },
      { value: "no_brim", label: "Off" },
      { value: "outer_only", label: "Outer" },
      { value: "brim_ears", label: "Ears" },
    ],
    read: (get) => text(get("brim_type")),
    write: (v) => ({ brim_type: v }),
  },
];

/** A step row's next value, kept in range and in Orca's form. */
export function stepValue(row: StepRow, current: unknown, dir: 1 | -1): string {
  const n = num(current) ?? row.min;
  const next = Math.min(row.max, Math.max(row.min, Math.round((n + dir * row.step) / row.step) * row.step));
  return row.percent ? `${next}%` : String(next);
}

/** Text shown for a row's value. */
export function rowText(row: CommonRow, v: (k: string) => unknown): string {
  if (row.kind === "step") {
    const n = num(v(row.key));
    return n == null ? "—" : `${n}${row.unit && row.unit !== "%" ? ` ${row.unit}` : row.unit ?? ""}`;
  }
  const cur = row.read(v);
  return row.options.find((o) => o.value === cur)?.label ?? cur;
}

export function rowChanged(row: CommonRow, overrides: Values): boolean {
  return row.keys.some((k) => k in overrides);
}

export function tabChanges(tab: Tab, overrides: Values): number {
  return COMMON.filter((r) => r.tab === tab && rowChanged(r, overrides)).length;
}

/** "Tree supports (plate only) · 3 walls · 15 % gyroid · 5/3 top/bottom · auto brim". */
export function summary(get: (k: string) => unknown): string {
  const sup = !truthy(get("enable_support"))
    ? "No supports"
    : `${text(get("support_type")).startsWith("tree") ? "Tree" : "Normal"} supports${truthy(get("support_on_build_plate_only")) ? " (plate only)" : ""}`;
  const walls = num(get("wall_loops"));
  const inf = num(get("sparse_infill_density"));
  const top = num(get("top_shell_layers"));
  const bottom = num(get("bottom_shell_layers"));
  const brim = text(get("brim_type"));
  const brimText: Record<string, string> = { auto_brim: "auto brim", no_brim: "no brim", outer_only: "outer brim", brim_ears: "brim ears" };
  return [
    sup,
    walls != null ? `${walls} wall${walls === 1 ? "" : "s"}` : null,
    inf != null ? `${inf} % ${text(get("sparse_infill_pattern"))}`.trim() : null,
    top != null && bottom != null ? `${top}/${bottom} top/bottom` : null,
    brim ? (brimText[brim] ?? brim.replace(/_/g, " ")) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** "Walls: 3 (preset 2)" lines for Result's "Changed from the preset". */
export function changeList(
  base: Values,
  overrides: Values,
  label: (k: string) => string,
  isBool: (k: string) => boolean = () => false,
): string[] {
  const show = (k: string, v: unknown) => (isBool(k) ? (truthy(v) ? "on" : "off") : text(v) || "—");
  return Object.keys(overrides)
    .sort()
    .map((k) => `${label(k)}: ${show(k, overrides[k])} (preset ${show(k, base[k])})`);
}

// ── orientation ─────────────────────────────────────────────────────────────

/** Row-major 3 × 3 rotation, model → bed. */
export type Rot = number[];
export const IDENTITY: Rot = [1, 0, 0, 0, 1, 0, 0, 0, 1];

export function mul(a: Rot, b: Rot): Rot {
  const o = new Array(9).fill(0);
  for (let r = 0; r < 3; r++) for (let c = 0; c < 3; c++) for (let k = 0; k < 3; k++) o[r * 3 + c] += a[r * 3 + k] * b[k * 3 + c];
  return o.map((x) => (Math.abs(x) < 1e-12 ? 0 : x));
}

export function apply(r: Rot, v: [number, number, number]): [number, number, number] {
  return [r[0] * v[0] + r[1] * v[1] + r[2] * v[2], r[3] * v[0] + r[4] * v[1] + r[5] * v[2], r[6] * v[0] + r[7] * v[1] + r[8] * v[2]];
}

/** A quarter turn about a bed axis, after the current rotation. */
export function turn(r: Rot, axis: "x" | "y" | "z"): Rot {
  const q: Record<string, Rot> = {
    x: [1, 0, 0, 0, 0, -1, 0, 1, 0],
    y: [0, 0, 1, 0, 1, 0, -1, 0, 0],
    z: [0, -1, 0, 1, 0, 0, 0, 0, 1],
  };
  return mul(q[axis], r);
}

function norm(v: [number, number, number]): [number, number, number] {
  const l = Math.hypot(v[0], v[1], v[2]) || 1;
  return [v[0] / l, v[1] / l, v[2] / l];
}

/** The rotation that turns a model-space face normal straight down (-Z). */
export function layOn(n: [number, number, number]): Rot {
  const a = norm(n);
  const b: [number, number, number] = [0, 0, -1];
  const c = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  if (c > 1 - 1e-9) return [...IDENTITY];
  if (c < -1 + 1e-9) return [1, 0, 0, 0, -1, 0, 0, 0, -1]; // facing up: half turn about X
  const v: [number, number, number] = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const k = 1 / (1 + c);
  return [
    v[0] * v[0] * k + c,
    v[0] * v[1] * k - v[2],
    v[0] * v[2] * k + v[1],
    v[1] * v[0] * k + v[2],
    v[1] * v[1] * k + c,
    v[1] * v[2] * k - v[0],
    v[2] * v[0] * k - v[1],
    v[2] * v[1] * k + v[0],
    v[2] * v[2] * k + c,
  ];
}

/** What the server is told: the model-space normal that ends up facing down (none when unturned). */
export function groundOf(r: Rot): Ground | null {
  const down: [number, number, number] = [-r[6], -r[7], -r[8]];
  if (Math.abs(down[2] + 1) < 1e-6) return null;
  // "+ 0" turns -0 into 0 (the server sees plain numbers either way).
  const round = (x: number) => Math.round(x * 1e6) / 1e6 + 0;
  return { by: "normal", normal: [round(down[0]), round(down[1]), round(down[2])] };
}

/** Triangle soup (x y z × 3 per triangle) → its flat faces: normal, area, triangle ids. */
export interface Face {
  normal: [number, number, number];
  area: number;
  tris: number[];
}

export function flatFaces(tri: Float32Array): Face[] {
  const map = new Map<string, Face>();
  for (let t = 0; t < tri.length / 9; t++) {
    const o = t * 9;
    const ux = tri[o + 3] - tri[o], uy = tri[o + 4] - tri[o + 1], uz = tri[o + 5] - tri[o + 2];
    const vx = tri[o + 6] - tri[o], vy = tri[o + 7] - tri[o + 1], vz = tri[o + 8] - tri[o + 2];
    const n: [number, number, number] = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    const len = Math.hypot(...n);
    if (len < 1e-12) continue;
    const u = norm(n);
    const d = u[0] * tri[o] + u[1] * tri[o + 1] + u[2] * tri[o + 2];
    // Same direction (to ~0.6°) and the same plane (to 0.05 mm).
    const key = `${Math.round(u[0] * 100)},${Math.round(u[1] * 100)},${Math.round(u[2] * 100)},${Math.round(d * 20)}`;
    const f = map.get(key) ?? { normal: u, area: 0, tris: [] };
    f.area += len / 2;
    f.tris.push(t);
    map.set(key, f);
  }
  return [...map.values()];
}

export function faceOf(faces: Face[], triangle: number): Face | null {
  return faces.find((f) => f.tris.includes(triangle)) ?? null;
}

export function largestFace(faces: Face[]): Face | null {
  return faces.reduce<Face | null>((a, f) => (!a || f.area > a.area ? f : a), null);
}

/** Size on the bed (x, y, z mm) after the rotation. */
export function sizeAfter(tri: Float32Array, r: Rot): [number, number, number] {
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < tri.length; i += 3) {
    const p = apply(r, [tri[i], tri[i + 1], tri[i + 2]]);
    for (let a = 0; a < 3; a++) {
      lo[a] = Math.min(lo[a], p[a]);
      hi[a] = Math.max(hi[a], p[a]);
    }
  }
  if (!Number.isFinite(lo[0])) return [0, 0, 0];
  return [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
}

// ── bed and fit ─────────────────────────────────────────────────────────────

export interface Bed {
  width: number;
  depth: number;
  height: number | null;
}

/** From Orca's `printable_area` ("0x0", "256x0", …) and `printable_height`. */
export function bedOf(values: Values): Bed | null {
  const area = values.printable_area;
  const pts = (Array.isArray(area) ? area : text(area).split(","))
    .map((p) => String(p).split("x").map(Number))
    .filter((p) => p.length === 2 && p.every(Number.isFinite));
  if (pts.length < 3) return null;
  const xs = pts.map((p) => p[0]);
  const ys = pts.map((p) => p[1]);
  return { width: Math.max(...xs) - Math.min(...xs), depth: Math.max(...ys) - Math.min(...ys), height: num(values.printable_height) };
}

export interface PartSize {
  name: string;
  size: [number, number, number];
}

/** Why a part can't be printed on this bed (either way round on the plate), or null. */
export function fitProblem(parts: PartSize[], bed: Bed | null): string | null {
  if (!bed) return null;
  for (const p of parts) {
    const [x, y, z] = p.size;
    const flat = (x <= bed.width && y <= bed.depth) || (y <= bed.width && x <= bed.depth);
    if (!flat) return `${p.name} is ${Math.round(x)} × ${Math.round(y)} mm; the bed is ${Math.round(bed.width)} × ${Math.round(bed.depth)} mm.`;
    if (bed.height != null && z > bed.height) return `${p.name} is ${Math.round(z)} mm tall; this printer prints up to ${Math.round(bed.height)} mm.`;
  }
  return null;
}

/** A preview layout: copies in rows, centred; what doesn't fit goes on the next plate. */
export interface Placed {
  part: number;
  copy: number;
  x: number;
  y: number;
  plate: number;
}

export function arrange(sizes: [number, number][], copies: number[], bed: Bed, gap = 6): Placed[] {
  const out: Placed[] = [];
  let x = 0, y = 0, row = 0, plate = 0;
  sizes.forEach(([w, d], part) => {
    for (let copy = 0; copy < (copies[part] ?? 1); copy++) {
      if (x > 0 && x + w > bed.width) {
        x = 0;
        y += row + gap;
        row = 0;
      }
      if (y > 0 && y + d > bed.depth) {
        plate++;
        x = 0;
        y = 0;
        row = 0;
      }
      out.push({ part, copy, x: x + w / 2, y: y + d / 2, plate });
      x += w + gap;
      row = Math.max(row, d);
    }
  });
  // Centre each plate's content on the bed.
  for (let p = 0; p <= plate; p++) {
    const on = out.filter((o) => o.plate === p);
    if (!on.length) continue;
    const ext = on.map((o) => {
      const [w, d] = sizes[o.part];
      return [o.x - w / 2, o.y - d / 2, o.x + w / 2, o.y + d / 2];
    });
    const dx = (bed.width - Math.max(...ext.map((e) => e[2])) - Math.min(...ext.map((e) => e[0]))) / 2;
    const dy = (bed.depth - Math.max(...ext.map((e) => e[3])) - Math.min(...ext.map((e) => e[1]))) / 2;
    on.forEach((o) => {
      o.x += dx;
      o.y += dy;
    });
  }
  return out;
}

// ── printers ────────────────────────────────────────────────────────────────

export interface PrinterChoice {
  id: number;
  name: string;
  state: string;
  mapped: boolean;
  /** Loaded filament matches the parts' material. */
  match: boolean;
  /** Seconds until a busy printer is free. */
  left: number | null;
}

const rank = (p: PrinterChoice) => (!p.mapped ? 5 : p.state === "idle" ? (p.match ? 0 : 1) : p.state === "printing" || p.state === "paused" ? 2 : 3);

/** Idle with matching filament first, then idle, then busy (soonest free first), offline, unmapped last. */
export function sortPrinters(ps: PrinterChoice[]): PrinterChoice[] {
  return [...ps].sort((a, b) => rank(a) - rank(b) || (a.left ?? 0) - (b.left ?? 0) || a.name.localeCompare(b.name));
}

// ── filament per part ───────────────────────────────────────────────────────

export type FilChoice = { kind: "slot"; slot: number } | { kind: "spool"; spoolId: number } | { kind: "auto" };

export interface Pick {
  slot: number | null;
  spool_id: number | null;
  filament_id: number | null;
  preset: string | null;
}

/** The request's filament list (each choice once) and each part's 1-based index into it. */
export function filamentPicks(choices: FilChoice[]): { filaments: Pick[]; index: number[] } {
  const filaments: Pick[] = [];
  const keys: string[] = [];
  const index = choices.map((c) => {
    const key = c.kind === "slot" ? `s${c.slot}` : c.kind === "spool" ? `p${c.spoolId}` : "auto";
    let i = keys.indexOf(key);
    if (i < 0) {
      keys.push(key);
      filaments.push({
        // "auto": no slot, so the server takes the first loaded slot or a generic profile.
        slot: c.kind === "slot" ? c.slot : null,
        spool_id: c.kind === "spool" ? c.spoolId : null,
        filament_id: null,
        preset: null,
      });
      i = keys.length - 1;
    }
    return i + 1;
  });
  return { filaments, index };
}

/** A process preset's layer height from its name ("0.20mm Standard @BBL A1" → 0.2). */
export function layerOf(name: string): number | null {
  const m = /^(\d+(?:\.\d+)?)\s*mm\b/i.exec(name.trim());
  return m ? Number(m[1]) : null;
}

/**
 * The quality a slice starts on: the person's last pick for this printer and nozzle, then
 * the printer's set default, then "0.20mm Standard", then the layer height nearest 0.20 mm
 * (never simply the first, which is the thinnest).
 */
export function pickQuality(list: string[], setDefault: string | null, last: string | null): string | null {
  if (last && list.includes(last)) return last;
  if (setDefault && list.includes(setDefault)) return setDefault;
  // Small and large nozzles name their own "Standard" (0.10 mm on a 0.2, 0.30 on a 0.6).
  const nearest = (among: string[]) => {
    let best: string | null = null;
    let gap = Infinity;
    for (const p of among) {
      const h = layerOf(p);
      if (h == null) continue;
      const g = Math.abs(h - 0.2);
      if (g < gap - 1e-9) {
        best = p;
        gap = g;
      }
    }
    return best;
  };
  return nearest(list.filter((p) => / Standard\b/i.test(p))) ?? nearest(list) ?? list[0] ?? null;
}

/** What a 3MF project's filament asks for, and what a printer slot holds. */
export interface FilWant {
  material: string | null;
  colour: string | null;
}

const hexOf = (c: string | null | undefined) => (c ? c.replace(/^#/, "").slice(0, 6).toUpperCase() : null);

function rgb(h: string): [number, number, number] {
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) || 0) as [number, number, number];
}

/** A material's family for matching: "PLA+", "PLA Silk", "pla" → "PLA"; "PETG-CF" → "PETG". */
export function materialBase(m: string | null | undefined): string | null {
  const t = m?.trim().split(/[^A-Za-z0-9]/)[0]?.toUpperCase();
  return t ? t : null;
}

export type LoadedLike = { tool: number; material: string | null; colour: string | null };

/** Loaded slots, the nearest colour to `colour` first (slots with no colour last). */
export function byColour<T extends { colour: string | null }>(slots: T[], colour: string | null): T[] {
  const want = hexOf(colour);
  if (!want) return [...slots];
  const [r, g, b] = rgb(want);
  const dist = (s: T) => {
    const h = hexOf(s.colour);
    if (!h) return Number.MAX_SAFE_INTEGER;
    const [r2, g2, b2] = rgb(h);
    return (r - r2) ** 2 + (g - g2) ** 2 + (b - b2) ** 2;
  };
  return [...slots].sort((a, b2) => dist(a) - dist(b2));
}

/**
 * A loaded slot for each filament of a 3MF project: same material, nearest colour. With
 * nothing of that material loaded, the nearest colour of any material; the filament is
 * then "missing" (see [`missingFilaments`]) until the person remaps or loads it. No slot
 * at all = "auto". Slots may repeat: two grey filaments can share one grey spool.
 */
export function matchFilaments(wants: FilWant[], loaded: LoadedLike[]): FilChoice[] {
  return autoMatch(wants, loaded).map((a) => a.choice);
}

/** CIE Lab of an `RRGGBB` colour (D65). */
function lab(hex: string): [number, number, number] {
  const lin = (v: number) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const [r, g, b] = rgb(hex).map(lin);
  const x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
  const y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  const z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
  const f = (t: number) => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116);
  return [116 * f(y) - 16, 500 * (f(x) - f(y)), 200 * (f(y) - f(z))];
}

/** How different two colours look (CIE76 ΔE: ~2 just visible, ~10 clearly, 40+ another colour). Unknown → null. */
export function deltaE(a: string | null | undefined, b: string | null | undefined): number | null {
  const x = hexOf(a);
  const y = hexOf(b);
  if (!x || !y || !/^[0-9A-F]{6}$/.test(x) || !/^[0-9A-F]{6}$/.test(y)) return null;
  const [l1, a1, b1] = lab(x);
  const [l2, a2, b2] = lab(y);
  return Math.hypot(l1 - l2, a1 - a2, b1 - b2);
}

/** Past this ΔE a loaded colour isn't a match: the pick is flagged, not trusted. */
export const FAR_DELTA_E = 35;

export interface AutoPick {
  choice: FilChoice;
  /** How far the slot's colour is from the file's (null: one of them has none). */
  deltaE: number | null;
  /** No loaded colour is close: "no close colour, pick one". */
  far: boolean;
}

/**
 * A loaded slot for each file filament: the same material, the nearest colour (ΔE in Lab).
 * Different file colours take different slots when one close enough is free (red goes to
 * the red slot, not to black after black is taken); otherwise slots repeat (two greys can
 * share one grey spool). The same filaments in the same order always get the same answer.
 */
export function autoMatch(wants: FilWant[], loaded: LoadedLike[]): AutoPick[] {
  const cands = wants.map((w) => {
    const mat = materialBase(w.material);
    const same = loaded.filter((s) => mat != null && materialBase(s.material) === mat);
    const pool = same.length ? same : loaded.filter((s) => s.material || s.colour);
    return byColour(pool, w.colour).map((s) => ({ tool: s.tool, d: deltaE(w.colour, s.colour) }));
  });
  const out: AutoPick[] = wants.map(() => ({ choice: { kind: "auto" }, deltaE: null, far: false }));
  // The closest matches choose first.
  const order = wants.map((_, i) => i).sort((a, b) => (cands[a][0]?.d ?? 1e9) - (cands[b][0]?.d ?? 1e9) || a - b);
  const taken = new Set<number>();
  for (const i of order) {
    const list = cands[i];
    if (!list.length) continue;
    const best = list[0];
    const free = best.d == null ? undefined : list.find((c) => !taken.has(c.tool) && c.d != null && (c.d <= 12 || c.d <= (best.d as number) + 5));
    const pick = free ?? best;
    taken.add(pick.tool);
    out[i] = { choice: { kind: "slot", slot: pick.tool }, deltaE: pick.d, far: pick.d != null && pick.d > FAR_DELTA_E };
  }
  return out;
}

const COLOUR_NAMES: [string, string][] = [
  ["white", "FFFFFF"],
  ["black", "000000"],
  ["grey", "8E8E8E"],
  ["silver", "C0C0C0"],
  ["red", "C8102E"],
  ["dark red", "7A1712"],
  ["orange", "FF7A1A"],
  ["yellow", "F7D417"],
  ["beige", "F2D4B0"],
  ["brown", "7B4A2A"],
  ["green", "1E9E3A"],
  ["dark green", "1F4D2B"],
  ["light green", "9BE37A"],
  ["teal", "13A89E"],
  ["blue", "1F4FD1"],
  ["navy", "14213D"],
  ["light blue", "7EC8F2"],
  ["purple", "7B3FB5"],
  ["pink", "F28DB2"],
  ["magenta", "D6248B"],
];

/** A plain name for a colour ("beige", "dark green"), the nearest of a short list; null when unknown. */
export function colourName(hex: string | null | undefined): string | null {
  let best: string | null = null;
  let d = Infinity;
  for (const [name, h] of COLOUR_NAMES) {
    const e = deltaE(hex, h);
    if (e != null && e < d) {
      d = e;
      best = name;
    }
  }
  return best;
}

/** "PLA · beige": how a file filament is named in lists. */
export function filLabel(w: FilWant): string {
  return [w.material ?? "Filament", colourName(w.colour)].filter(Boolean).join(" · ");
}

/** The key of a file filament for sharing one pick: material family and colour. */
export const filKey = (w: FilWant): string => `${materialBase(w.material) ?? "?"}|${hexOf(w.colour) ?? "?"}`;

export interface FilGroup {
  key: string;
  want: FilWant;
  /** Which part (index) and which of its filaments (0-based) print it. */
  uses: { part: number; index: number }[];
}

/** The distinct file filaments of the parts on the bed (material + colour), in first-seen order. */
export function groupFilaments(parts: (FilWant[] | null | undefined)[]): FilGroup[] {
  const m = new Map<string, FilGroup>();
  parts.forEach((ws, part) =>
    (ws ?? []).forEach((want, index) => {
      const key = filKey(want);
      const g = m.get(key) ?? { key, want, uses: [] };
      g.uses.push({ part, index });
      m.set(key, g);
    }),
  );
  return [...m.values()];
}

/**
 * The project filaments whose pick prints a different material than the file asks for
 * and that the person hasn't accepted yet: these need a remap or a spool loaded.
 */
export function missingFilaments(wants: FilWant[], picks: FilChoice[], loaded: LoadedLike[], accepted: boolean[]): number[] {
  const out: number[] = [];
  // A printer that says nothing about what it holds can't be checked.
  if (!loaded.some((s) => materialBase(s.material))) return out;
  wants.forEach((w, i) => {
    const want = materialBase(w.material);
    if (!want || accepted[i]) return;
    const c = picks[i];
    const got = c?.kind === "slot" ? materialBase(loaded.find((s) => s.tool === c.slot)?.material) : null;
    // A spool from stock was picked by hand: that's the person's choice.
    if (c?.kind === "spool") return;
    if (got !== want) out.push(i);
  });
  return out;
}

export interface PlateCheck {
  /** The materials the plate prints with, as picked ("PLA", "PETG"). */
  materials: string[];
  /** Filaments (1-based) on the plate that aren't loaded. */
  missing: number[];
  /** More than one material family on the plate: Orca may refuse it (code -62). */
  mixed: boolean;
}

/**
 * Each plate's filaments as they will print: the material of the slot picked for each
 * (else the file's own), which aren't loaded, and whether the plate mixes materials.
 */
export function plateChecks(
  plateFils: Record<number, number[]>,
  wants: FilWant[],
  picks: FilChoice[],
  loaded: LoadedLike[],
  missing: number[],
): Record<number, PlateCheck> {
  const out: Record<number, PlateCheck> = {};
  for (const [k, fils] of Object.entries(plateFils)) {
    const mats = new Set<string>();
    for (const f of fils) {
      const c = picks[f - 1];
      const slotMat = c?.kind === "slot" ? materialBase(loaded.find((s) => s.tool === c.slot)?.material) : null;
      const m = slotMat ?? materialBase(wants[f - 1]?.material);
      if (m) mats.add(m);
    }
    const materials = [...mats].sort();
    out[Number(k)] = { materials, missing: fils.filter((f) => missing.includes(f - 1)), mixed: materials.length > 1 };
  }
  return out;
}

/** Orca refuses filaments far apart in temperature on one plate (code -62). */
export function isTempMixError(error: string | null | undefined): boolean {
  return !!error && error.includes("code -62");
}

// ── result ──────────────────────────────────────────────────────────────────

export function duration(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h ? `${h} h ${String(m).padStart(2, "0")} m` : `${m} m`;
}

/**
 * What Send opens for the plate on screen of a saved slice: the one `.gcode.3mf` on
 * that plate, or that plate's own G-code file (no plate choice needed then).
 */
export function sendTarget(job: SliceJobInfo, plate: number): { fileId: number; plate: number } | null {
  const ids = job.saved_entry_ids.length ? job.saved_entry_ids : job.saved_entry_id != null ? [job.saved_entry_id] : [];
  if (!ids.length) return null;
  if (job.saved_format === "gcode") {
    const i = Math.max(0, job.plates.findIndex((p) => p.index === plate));
    return { fileId: ids[Math.min(i, ids.length - 1)], plate: 1 };
  }
  return { fileId: ids[0], plate };
}

/** Grams per filament slot (1-based) over every plate. */
export function gramsPerFilament(job: SliceJobInfo): Map<number, number> {
  const out = new Map<number, number>();
  for (const p of job.plates) for (const f of p.filaments) out.set(f.id, (out.get(f.id) ?? 0) + f.weight_g);
  if (!out.size) {
    const total = job.plates.reduce((a, p) => a + p.weight_g, 0);
    if (total > 0) out.set(1, total);
  }
  return out;
}

// ── models ──────────────────────────────────────────────────────────────────

interface SceneLike {
  meshes: { positions: Float32Array; groups: Uint32Array[] }[];
  parts: { mesh: number; plate: number; matrix: number[]; colours: (string | null)[]; filaments?: (number | null)[] }[];
}

/**
 * A Library model (`/model` scene) as one triangle soup in file coordinates (an STL's
 * own; a 3MF's parts placed by their matrices, plate 1 or the off-plate objects), its
 * first named colour, and per triangle the project filament it prints with (1-based,
 * painted faces included; 0 = none named).
 */
export function sceneTriangles(scene: SceneLike, only?: number): { tri: Float32Array; colour: string | null; fils: Uint8Array } {
  const plates = new Set(scene.parts.map((p) => p.plate));
  const plate = only != null && plates.has(only) ? only : plates.has(1) ? 1 : Math.min(...plates);
  const parts = scene.parts.filter((p) => p.plate === plate);
  let count = 0;
  for (const p of parts) for (const g of scene.meshes[p.mesh]?.groups ?? []) count += g.length;
  const out = new Float32Array(count * 3);
  const fils = new Uint8Array(count / 3);
  let o = 0;
  let colour: string | null = null;
  for (const p of parts) {
    const mesh = scene.meshes[p.mesh];
    if (!mesh) continue;
    const m = p.matrix;
    colour ??= p.colours.find((c): c is string => !!c) ?? null;
    for (const [gi, g] of mesh.groups.entries()) {
      fils.fill(Math.min(255, p.filaments?.[gi] ?? 0), o / 9, o / 9 + g.length / 3);
      for (const idx of g) {
        const x = mesh.positions[idx * 3], y = mesh.positions[idx * 3 + 1], z = mesh.positions[idx * 3 + 2];
        // 3MF row vectors: p' = p · M (m00 m01 m02 / m10 … / m30 m31 m32).
        out[o++] = x * m[0] + y * m[3] + z * m[6] + m[9];
        out[o++] = x * m[1] + y * m[4] + z * m[7] + m[10];
        out[o++] = x * m[2] + y * m[5] + z * m[8] + m[11];
      }
    }
  }
  return { tri: out, colour, fils };
}

/**
 * A colour that stays readable on the dark bed: near-black is lifted and near-white
 * toned down a little (the legend keeps the true colour). `RRGGBB` in and out.
 */
export function viewColour(hex: string): string {
  const h = hex.replace(/^#/, "").slice(0, 6);
  if (!/^[0-9a-f]{6}$/i.test(h)) return h;
  const c = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
  const lum = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255;
  const lo = 0.16;
  const hi = 0.9;
  const t = lum < lo ? (lo - lum) / (1 - lum) : 0;
  const k = lum > hi ? hi / lum : 1;
  return c
    .map((v) => Math.round((v + (255 - v) * t) * k))
    .map((v) => v.toString(16).padStart(2, "0"))
    .join("");
}

// ── setting a printer up ────────────────────────────────────────────────────

export interface Suggestion {
  mapping: PrinterMapping;
  by: SuggestedBy;
  nozzle: number;
}

/** What Foreman would set an unmapped printer up with, at the nozzle it slices with. */
export function suggestionOf(view: MappingView | null | undefined): Suggestion | null {
  if (!view || view.nozzles.some((n) => n.mapping)) return null;
  const at = view.nozzles.find((n) => Math.abs(n.nozzle - view.current) < 0.001) ?? view.nozzles.find((n) => n.suggestion);
  if (!at?.suggestion || !at.suggested_by) return null;
  return { mapping: { ...at.suggestion, nozzle: at.nozzle }, by: at.suggested_by, nozzle: at.nozzle };
}

/** Set up without asking: a Bambu printer whose model (or a profile set on it)
 *  names the machine exactly. Guesses wait for one click. */
export function autoMapOf(firmware: string, view: MappingView | null | undefined): PrinterMapping | null {
  const s = suggestionOf(view);
  return s && firmware === "bambu" && (s.by === "model" || s.by === "profile") ? s.mapping : null;
}

export const SUGGESTED_BY: Record<SuggestedBy, string> = {
  profile: "the profile set on the printer",
  model: "the model it reports",
  name: "its name",
  bed: "its bed size and kinematics",
  generic: "a generic Klipper printer",
  sibling: "its other nozzle sizes",
};
