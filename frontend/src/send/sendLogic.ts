/**
 * Send flow decisions (UI phase D). The server decides every verdict, its group
 * (`Verdict::group`) and its actions (`Verdict::actions`); this file only reads them.
 */
import type { CompatResult } from "../api/types/CompatResult";
import type { LoadCandidate } from "../api/types/LoadCandidate";
import type { SendFile } from "../api/types/SendFile";
import type { SendGroup } from "../api/types/SendGroup";
import type { ToolUsage } from "../api/types/ToolUsage";
import type { PartBounds } from "../api/types/PartBounds";
import type { Verdict } from "../api/types/Verdict";
import type { FilamentOption } from "../ui/FilamentPicker";

export const GROUPS: { key: SendGroup; title: string }[] = [
  { key: "now", title: "Can print now" },
  { key: "fix", title: "Needs something first" },
  { key: "cannot", title: "Can't print this file" },
];

/** Rows per group, in the server's order (best first). */
export function groupRows(rows: CompatResult[]): Record<SendGroup, CompatResult[]> {
  const out: Record<SendGroup, CompatResult[]> = { now: [], fix: [], cannot: [] };
  for (const r of rows) out[r.group].push(r);
  return out;
}

/** The slicer's printer first in its group (Send from the slicer). */
export function focusFirst(groups: Record<SendGroup, CompatResult[]>, printerId: number | null): Record<SendGroup, CompatResult[]> {
  if (printerId == null) return groups;
  const out = { ...groups };
  for (const k of Object.keys(out) as SendGroup[]) {
    const i = out[k].findIndex((r) => Number(r.printer_id) === printerId);
    if (i > 0) out[k] = [out[k][i], ...out[k].slice(0, i), ...out[k].slice(i + 1)];
  }
  return out;
}

export type RowButton = "print_now" | "queue";

/** Buttons on a printer row: exactly what `result.actions` allows; the `cannot`
 *  group shows its reason only (approved mock). */
export function rowButtons(r: CompatResult): RowButton[] {
  if (r.group === "cannot") return [];
  const out: RowButton[] = [];
  if (r.actions.print_now) out.push("print_now");
  if (r.actions.queue) out.push("queue");
  return out;
}

/** The inline fix on a `fix` row. */
export function fixLabel(v: Verdict): string | null {
  if (v === "no_spool") return "Load spool…";
  if (v === "material" || v === "not_enough") return "Swap spool…";
  return null;
}

/** Short badge word per verdict. */
export const BADGE: Record<Verdict, { word: string; tone: "ok" | "warn" | "info" | "bad" | "off" }> = {
  ready: { word: "Ready", tone: "ok" },
  plate: { word: "Clear plate", tone: "warn" },
  busy: { word: "Busy", tone: "info" },
  material: { word: "Wrong material", tone: "warn" },
  no_spool: { word: "No spool", tone: "warn" },
  not_enough: { word: "Not enough", tone: "warn" },
  too_big: { word: "Too big", tone: "bad" },
  nozzle: { word: "Profile mismatch", tone: "bad" },
  offline: { word: "Offline", tone: "off" },
  unsupported: { word: "Can't take this file", tone: "bad" },
  cloud_only: { word: "Watch-only", tone: "off" },
  gcode: { word: "Needs re-slice", tone: "bad" },
  macros: { word: "Start G-code doesn't match", tone: "bad" },
};

/** Fleet queue: on when some printer could ever take the file (its actions allow a
 *  queue, the same rule the server uses to refuse a lane); else off, with why. */
export function fleetQueue(rows: CompatResult[]): { enabled: boolean; reason: string | null } {
  if (rows.length === 0) return { enabled: false, reason: "No printers in the fleet yet" };
  if (rows.some((r) => r.actions.queue)) return { enabled: true, reason: null };
  if (rows.some((r) => r.verdict === "gcode" || r.verdict === "macros"))
    return { enabled: false, reason: "No printer can take this file as it is. Re-slice for one of them." };
  return { enabled: false, reason: "No printer in the fleet can ever take this file" };
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** File step: how many printers can take it. */
export function fitSummary(f: Pick<SendFile, "now" | "fix">): { text: string; tone: "ok" | "warn" | "bad" } {
  if (f.now > 0) return { text: `${plural(f.now, "printer", "printers")} can take it`, tone: "ok" };
  if (f.fix > 0) return { text: `${plural(f.fix, "printer", "printers")} after a spool load`, tone: "warn" };
  return { text: "no printer can take it", tone: "bad" };
}

/** "PLA" / "PLA + PETG" (unique, in tool order). */
export function materials(tools: ToolUsage[]): string | null {
  const m = [...new Set(tools.map((t) => t.material).filter((x): x is string => !!x))];
  return m.length ? m.join(" + ") : null;
}

export function grams(tools: ToolUsage[]): number | null {
  const g = tools.reduce((a, t) => a + (t.grams ?? 0), 0);
  return g > 0 ? g : null;
}

export function duration(secs: number | null | undefined): string | null {
  if (!secs) return null;
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h ? `${h} h ${String(m).padStart(2, "0")} m` : `${m} m`;
}

/** "PLA · 12 g · 1 h 05 m · sliced for Voron 0.4" (missing parts left out). */
export function fileFacts(tools: ToolUsage[], secs: number | null, slicedFor: string | null): string {
  const g = grams(tools);
  return [materials(tools), g != null ? `${Math.round(g)} g` : null, duration(secs), slicedFor ? `sliced for ${slicedFor}` : null]
    .filter(Boolean)
    .join(" · ");
}

/** The tool a spool fix loads: the first tool the file names a material for. */
export function fixTool(tools: ToolUsage[]): { tool: number; material: string | null } {
  const t = tools.find((x) => x.material);
  return { tool: t?.index ?? 0, material: t?.material ?? null };
}

const norm = (s: string | null | undefined) => (s ?? "").toUpperCase().replace(/[^A-Z0-9]/g, "");

/** Spools offered by the inline fix: the file's material only, never a blocked one. */
export function spoolOptions(cands: LoadCandidate[], material: string | null): FilamentOption[] {
  return cands
    .filter((c) => !c.blocked && (!material || norm(c.spool.material) === norm(material)))
    .map((c) => ({
      id: c.spool.id,
      name: `#${c.spool.id} ${c.spool.name}`,
      vendor: c.spool.vendor,
      material: [c.spool.material, c.spool.modifier].filter(Boolean).join(" ") || null,
      colours: c.spool.multi_color_hexes.length ? c.spool.multi_color_hexes : c.spool.color_hex ? [c.spool.color_hex] : [],
      colour_kind: c.spool.multi_color_direction === "longitudinal" ? "longitudinal" : c.spool.multi_color_hexes.length ? "coaxial" : null,
      grams_left: c.spool.remaining_weight,
      grams_min: c.spool.remaining_min,
      grams_max: c.spool.remaining_max,
    }));
}

export type SendMode = "print_now" | "queue" | "fleet_queue";

export interface SendCall {
  mode: SendMode;
  printer_id?: number;
}

/** N copies = N jobs: Print now starts the first and queues the rest on the same
 *  printer; Queue / Fleet queue add N items. */
export function plan(mode: SendMode, printerId: number | null, copies: number): SendCall[] {
  const n = Math.max(1, Math.floor(copies));
  const at = printerId == null ? {} : { printer_id: printerId };
  if (mode === "print_now") return [{ mode, ...at }, ...Array.from({ length: n - 1 }, () => ({ mode: "queue" as const, ...at }))];
  if (mode === "queue") return Array.from({ length: n }, () => ({ mode, ...at }));
  return Array.from({ length: n }, () => ({ mode: "fleet_queue" as const }));
}

/** Toast after a send: what happened and where to look. */
export function outcome(mode: SendMode, file: string, printer: { id: number; name: string } | null, done: number, copies: number): {
  text: string;
  link: { to: string; label: string };
} {
  const rest = done - 1;
  const short = done < copies ? ` (${done} of ${copies} sent)` : "";
  if (mode === "print_now" && printer) {
    return {
      text: `Printing ${file} on ${printer.name}${rest > 0 ? ` · ${plural(rest, "more copy", "more copies")} queued` : ""}${short}`,
      link: { to: `/printer/${printer.id}`, label: `Open ${printer.name}` },
    };
  }
  const where = mode === "queue" && printer ? `${printer.name}'s queue` : "the fleet queue";
  return {
    text: `Queued ${done > 1 ? `${done} × ` : ""}${file} in ${where}${short}`,
    link: { to: "/jobs", label: "Open queue" },
  };
}

/** The printed part's footprint from the G-code ("60 × 50 mm"), not the bed the
 *  slicer profile was made for. */
/** Plate N of a multi-plate file: that plate's own picture (the thumb route's `plate`). */
export function plateThumb(url: string | null | undefined, plate: number): string | null {
  if (!url) return null;
  return plate > 1 ? `${url}${url.includes("?") ? "&" : "?"}plate=${plate}` : url;
}

export function partSize(meta: { part?: PartBounds | null } | null | undefined): string {
  const p = meta?.part;
  if (!p) return "—";
  return `${Math.round(p.max_x - p.min_x)} × ${Math.round(p.max_y - p.min_y)} mm`;
}
