/**
 * The printer Spools tab's rules: which spools the finder shows for a slot, in what
 * order, and when assigning one asks first. Material and colour matching follow the
 * server's (`foreman_core::filament`).
 */
import type { LoadedAt, LoadedSlot, SpoolFacts } from "../api/spools";

/** Colours closer than this count as the same (server: `COLOUR_MATCH_DISTANCE`). */
export const COLOUR_MATCH = 40;
export const LOW_CHIP_GRAMS = 100;

export interface Offer {
  spool: SpoolFacts;
  loaded: LoadedAt[];
  /** The guard refuses it on this printer (nozzle temperature and such). */
  blocked?: boolean;
}

/** What a slot holds, as far as anyone says: the tray first, else the assigned spool. */
export interface Target {
  material: string | null;
  colour: string | null;
}

export type Match = "match" | "colour" | "material";

const base = (m: string) => (m.split(/[-\s+_]/).find(Boolean) ?? "").toUpperCase();
const family = (m: string) => m.replace(/\d+$/, "");

export function materialsMatch(a: string, b: string): boolean {
  const [x, y] = [base(a), base(b)];
  if (!x || !y) return false;
  return x === y || (family(x) !== "" && (family(x) === y || family(y) === x));
}

export function colourDistance(a: string, b: string): number | null {
  const rgb = (h: string) => {
    const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(h);
    return m ? [m[1], m[2], m[3]].map((v) => parseInt(v, 16)) : null;
  };
  const [x, y] = [rgb(a), rgb(b)];
  return x && y ? Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]) : null;
}

function coloursOf(s: SpoolFacts): string[] {
  return s.multi_color_hexes.length ? s.multi_color_hexes : s.color_hex ? [s.color_hex] : [];
}

/** The nearest of the spool's colours to `colour`; far when it has none. */
function gap(s: SpoolFacts, colour: string): number {
  return Math.min(Infinity, ...coloursOf(s).map((c) => colourDistance(c, colour) ?? Infinity));
}

export function targetOf(slot: LoadedSlot | null): Target {
  return {
    material: slot?.tray?.material ?? slot?.spool?.material ?? null,
    colour: slot?.tray?.color ?? slot?.spool?.color_hex ?? null,
  };
}

/** How a spool compares with a target; `null` when there is nothing to compare with. */
export function matchOf(s: SpoolFacts, t: Target): Match | null {
  if (!t.material && !t.colour) return null;
  if (t.material && s.material && !materialsMatch(s.material, t.material)) return "material";
  if (t.colour && coloursOf(s).length && gap(s, t.colour) > COLOUR_MATCH) return "colour";
  return "match";
}

export interface Filters {
  q: string;
  notLoaded: boolean;
  low: boolean;
  /** Every material, not only the slot's. */
  showAll: boolean;
}

export function searchHit(o: Offer, q: string): boolean {
  const s = o.spool;
  const hay = [`#${s.id}`, s.name, s.vendor, s.material, s.modifier, s.location, s.color_hex, ...s.multi_color_hexes,
    s.color_hex ? colourName(s.color_hex) : null]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
  return q
    .toLowerCase()
    .replace(/#(?=[0-9a-f]{6})/g, "")
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

/**
 * The spools to list for a slot: the search and chips applied, then only those that
 * fit (the slot's material, and nothing the guard refuses) unless asked for all,
 * nearest colour first. `hidden` counts what that rule took out.
 */
export function finderList<T extends Offer>(offers: T[], target: Target, f: Filters): { shown: T[]; hidden: number } {
  const found = offers.filter(
    (o) =>
      searchHit(o, f.q) &&
      !(f.notLoaded && o.loaded.length > 0) &&
      !(f.low && !(o.spool.remaining_weight != null && o.spool.remaining_weight < LOW_CHIP_GRAMS)),
  );
  const same = found.filter(
    (o) => !o.blocked && (!target.material || matchOf(o.spool, { ...target, colour: null }) !== "material"),
  );
  const list = f.showAll ? found : same;
  const colour = target.colour;
  const shown = colour
    ? [...list].sort(
        (a, b) =>
          Number(matchOf(a.spool, target) === "material") - Number(matchOf(b.spool, target) === "material") ||
          gap(a.spool, colour) - gap(b.spool, colour) ||
          a.spool.id - b.spool.id,
      )
    : list;
  return { shown, hidden: found.length - same.length };
}

/** Asked once: the tray says something else, or the spool leaves another slot. */
export function needsConfirm(slot: LoadedSlot, o: Offer): boolean {
  const tray = slot.tray ? { material: slot.tray.material, colour: slot.tray.color } : null;
  const differs = !!tray && matchOf(o.spool, tray) !== "match" && matchOf(o.spool, tray) !== null;
  return differs || o.loaded.length > 0;
}

/** A plain name for a colour, for "PLA Blue". */
export function colourName(hex: string): string {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(hex);
  if (!m) return "";
  const [r, g, b] = [m[1], m[2], m[3]].map((v) => parseInt(v, 16) / 255);
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  if (l < 0.12) return "Black";
  if (l > 0.9) return "White";
  if (d < 0.1) return "Grey";
  const h = 60 * (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4);
  if (h < 15 || h >= 345) return "Red";
  if (h < 45) return l < 0.35 ? "Brown" : "Orange";
  if (h < 70) return "Yellow";
  if (h < 165) return "Green";
  if (h < 255) return "Blue";
  if (h < 290) return "Purple";
  return "Pink";
}

/**
 * How far an RFID spool's AMS reading is from Foreman's grams, and what the AMS would
 * make them; `null` when they agree (the AMS reads to about a percent).
 */
export function amsDrift(slot: LoadedSlot): { percent: number; grams: number } | null {
  const percent = slot.tray?.remaining;
  const s = slot.spool;
  if (percent == null || !s?.initial_weight || s.remaining_weight == null) return null;
  const grams = Math.round((percent / 100) * s.initial_weight);
  return Math.abs(grams - s.remaining_weight) > Math.max(20, s.initial_weight * 0.02) ? { percent, grams } : null;
}
