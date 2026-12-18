import type { SpoolRow } from "../api/types/SpoolRow";

/** What the printer can print: a hardened nozzle (abrasive filament) and its hottest nozzle. */
export interface PrinterLimits {
  hardened: boolean;
  maxNozzleTemp: number | null;
}

/** The file's filament the spool is for: its colour sorts the list, its material goes first. */
export interface SpoolWant {
  material?: string | null;
  colour?: string | null;
}

/** The least nozzle temperature a material needs (°C), when the spool states none. */
const MIN_TEMP: Record<string, number> = {
  PLA: 190,
  PETG: 220,
  PCTG: 230,
  TPU: 210,
  ABS: 240,
  ASA: 240,
  HIPS: 230,
  PC: 260,
  PA: 260,
  PAHT: 280,
  PET: 260,
  PPS: 300,
  PEI: 350,
  PEEK: 360,
};

/** "PLA+", "PETG-CF", "pa6-gf" → "PLA", "PETG", "PA". */
export function baseMaterial(m: string | null | undefined): string | null {
  const s = (m ?? "").toUpperCase().trim();
  if (!s) return null;
  const head = s.split(/[\s\-+/_]/)[0].replace(/\d+$/, "");
  return head || null;
}

/** Why this printer can't print a spool, or null when it can. */
export function cannotPrint(r: SpoolRow, lim: PrinterLimits): string | null {
  const s = r.spool;
  if (s.abrasive && !lim.hardened) return "abrasive: needs a hardened nozzle";
  if (lim.maxNozzleTemp != null) {
    const need = s.extruder_temp ?? MIN_TEMP[baseMaterial(s.material) ?? ""] ?? null;
    if (need != null && need > lim.maxNozzleTemp) return `needs ${need} °C, the nozzle reaches ${lim.maxNozzleTemp} °C`;
  }
  return null;
}

function rgb(hex: string | null | undefined): [number, number, number] | null {
  const h = (hex ?? "").replace(/^#/, "").slice(0, 6);
  if (!/^[0-9a-f]{6}$/i.test(h)) return null;
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
}

/** How far apart two colours look (weighted RGB, 0 = same); unknown colours are far. */
export function colourDistance(a: string | null | undefined, b: string | null | undefined): number {
  const x = rgb(a);
  const y = rgb(b);
  if (!x || !y) return 1e9;
  const rm = (x[0] + y[0]) / 2;
  const [dr, dg, db] = [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
  return Math.sqrt((2 + rm / 256) * dr * dr + 4 * dg * dg + (2 + (255 - rm) / 256) * db * db);
}

/** Every word in the id ("#12" or "12"), name, colour, vendor or material. */
export function matchesSpool(r: SpoolRow, q: string): boolean {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const s = r.spool;
  const hay = [`#${s.id}`, s.name, s.vendor ?? "", s.material ?? "", s.modifier ?? "", s.color_hex ?? "", ...s.multi_color_hexes]
    .join(" ")
    .toLowerCase();
  return words.every((w) => hay.includes(w) || w.replace(/^#/, "") === String(s.id));
}

export interface SpoolHit {
  row: SpoolRow;
  /** Why the printer can't print it (only listed with "show all"). */
  blocked: string | null;
}

/**
 * The spools for the search: not archived, matching the words, those the printer can
 * print (all with `showAll`, the others marked); the file's material first, then the
 * closest colour, then the fullest spool.
 */
export function searchSpools(stock: SpoolRow[], q: string, want: SpoolWant, lim: PrinterLimits, showAll: boolean): SpoolHit[] {
  const wantBase = baseMaterial(want.material);
  const hits = stock
    .filter((r) => !r.spool.archived && matchesSpool(r, q))
    .map((row) => ({ row, blocked: cannotPrint(row, lim) }))
    .filter((h) => showAll || !h.blocked);
  const key = (h: SpoolHit) => ({
    blocked: h.blocked ? 1 : 0,
    mat: wantBase && baseMaterial(h.row.spool.material) !== wantBase ? 1 : 0,
    dist: want.colour ? colourDistance(want.colour, h.row.spool.color_hex ?? h.row.spool.multi_color_hexes[0]) : 0,
    left: -(h.row.spool.remaining_weight ?? 0),
  });
  return hits
    .map((h) => ({ h, k: key(h) }))
    .sort((a, b) => a.k.blocked - b.k.blocked || a.k.mat - b.k.mat || a.k.dist - b.k.dist || a.k.left - b.k.left)
    .map((x) => x.h);
}
