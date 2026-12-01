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

/** "1,240 g" (grams left); null when unknown. Never "-0 g". */
export function gramsText(g: number | null | undefined): string | null {
  if (g == null || !Number.isFinite(g)) return null;
  return `${Math.max(0, Math.round(g)).toLocaleString()} g`;
}
