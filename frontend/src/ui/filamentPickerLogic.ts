import type { ColourKind } from "../api/types/ColourKind";

/**
 * One choice in the shared FilamentPicker. `FilamentRow` (/api/filaments) fits as is;
 * other lists map onto it.
 */
export interface FilamentOption {
  id: number;
  name: string;
  vendor?: string | null;
  material?: string | null;
  /** `RRGGBB` (with or without `#`), first = main colour; several = multi-colour. */
  colours: string[];
  /** How several colours are laid out; absent → segments. */
  colour_kind?: ColourKind | null;
  grams_left?: number | null;
  /** The least / most it could be, when the spool has a range ("≈ 450 g (440-460)"). */
  grams_min?: number | null;
  grams_max?: number | null;
  /** Non-archived spools of it; 0 → "no spool" instead of a weight. */
  spool_count?: number | null;
}

/** Every whitespace-separated word must appear in the name, material or vendor. */
export function matchesFilament(o: FilamentOption, q: string): boolean {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const hay = [o.name, o.material ?? "", o.vendor ?? ""].join(" ").toLowerCase();
  return words.every((w) => hay.includes(w));
}

/** CSS background for a swatch box: solid, hard segments (coaxial / unknown) or a gradient (longitudinal). */
export function swatchBackground(colours: string[], kind?: ColourKind | null): string | null {
  const cols = colours.filter(Boolean).map((h) => `#${h.replace(/^#/, "")}`);
  if (!cols.length) return null;
  if (cols.length === 1) return cols[0];
  if (kind === "longitudinal") return `linear-gradient(90deg, ${cols.join(", ")})`;
  const n = cols.length;
  const stops = cols.map((c, i) => `${c} ${((i / n) * 100).toFixed(2)}% ${(((i + 1) / n) * 100).toFixed(2)}%`).join(", ");
  return `linear-gradient(90deg, ${stops})`;
}

export const NO_SPOOL = "no spool";

/** "1,240 g" (grams left), "no spool" when there is none, null when unknown. Never "-0 g". */
export function gramsText(
  g: number | null | undefined,
  spools?: number | null,
  min?: number | null,
  max?: number | null,
): string | null {
  if (spools === 0) return NO_SPOOL;
  if (g == null || !Number.isFinite(g)) return null;
  const best = Math.max(0, Math.round(g)).toLocaleString();
  if (min == null || max == null || max - min < 1) return `${best} g`;
  return `≈ ${best} g (${Math.max(0, Math.round(min)).toLocaleString()}-${Math.round(max).toLocaleString()})`;
}
