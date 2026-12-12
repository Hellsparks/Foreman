/** Loaded spools + load spool flow (task 4.1). */
import { request } from "./client";
import type { EditSpool } from "./types/EditSpool";
import type { GuardResult } from "./types/GuardResult";
import type { GuardWarning } from "./types/GuardWarning";
import type { LoadCandidate } from "./types/LoadCandidate";
import type { LoadedAt } from "./types/LoadedAt";
import type { LoadedSlot } from "./types/LoadedSlot";
import type { LoadResult } from "./types/LoadResult";
import type { Range } from "./types/Range";
import type { SpoolFacts } from "./types/SpoolFacts";
import type { SpoolRow } from "./types/SpoolRow";
import type { UndoResult } from "./types/UndoResult";
import type { UsageEntry } from "./types/UsageEntry";

export type { EditSpool, GuardResult, GuardWarning, LoadCandidate, LoadedAt, LoadedSlot, LoadResult, Range, SpoolFacts, SpoolRow, UsageEntry };

/** WS topic for `spool_loaded` events. */
export const SPOOL_TOPICS = ["spool"];

export const spools = {
  list: (archived = false) => request<SpoolRow[]>("GET", `/api/spools${archived ? "?archived=true" : ""}`),
  loaded: () => request<LoadedSlot[]>("GET", "/api/spools/loaded"),
  slots: (printerId: number) => request<LoadedSlot[]>("GET", `/api/printers/${printerId}/spools`),
  candidates: (printerId: number, tool: number) =>
    request<LoadCandidate[]>("GET", `/api/printers/${printerId}/spools/candidates?tool=${tool}`),
  check: (printerId: number, tool: number, spool_id: number) =>
    request<GuardResult>("POST", `/api/printers/${printerId}/spools/check`, { tool, spool_id }),
  load: (printerId: number, tool: number, spool_id: number, override_reason?: string, confirm_write?: boolean) =>
    request<LoadResult>("POST", `/api/printers/${printerId}/spools/load`, {
      tool,
      spool_id,
      override_reason: override_reason ?? null,
      ...(confirm_write ? { confirm_write } : {}),
    }),
  unload: (printerId: number, tool: number) =>
    request<LoadedSlot>("POST", `/api/printers/${printerId}/spools/unload`, { tool }),
  /** Take back the last assignment to a slot, including what it set on the printer. */
  undo: (printerId: number, tool: number) =>
    request<UndoResult>("POST", `/api/printers/${printerId}/spools/undo`, { tool }),
  edit: (id: number, body: EditSpool) => request<SpoolFacts>("PATCH", `/api/spools/${id}`, body),
  /** The owner weighed the spool: it holds `remaining_weight` g (filament only). Resets its range. */
  reweigh: (id: number, remaining_weight: number) =>
    request<Range>("POST", `/api/spools/${id}/reweigh`, { remaining_weight }),
  /** The spool's usage ledger, newest first. */
  usage: (id: number) => request<UsageEntry[]>("GET", `/api/spools/${id}/usage`),
};

/** Low under this many grams (matches the server's guard floor). */
export const LOW_GRAMS = 150;

/** "PLA" / "PLA CF". */
export function materialLabel(s: SpoolFacts): string {
  return [s.material, s.modifier].filter(Boolean).join(" ") || "Unknown material";
}

/** "Single colour" / "Coextruded · 2 colours side by side" / "Gradient · 5 colours along the spool". */
export function colourKind(s: SpoolFacts): string {
  const n = s.multi_color_hexes.length;
  if (n < 2) return "Single colour";
  return s.multi_color_direction === "coaxial"
    ? `Coextruded · ${n} colours side by side`
    : `Gradient · ${n} colours along the spool`;
}

/** Fraction 0–1 of the spool left. */
export function leftFraction(s: SpoolFacts): number {
  if (s.remaining_weight == null || !s.initial_weight) return 0;
  return Math.max(0, Math.min(1, s.remaining_weight / s.initial_weight));
}

export function grams(g: number | null | undefined): string {
  return g == null ? "—" : `${Math.round(g)} g`;
}

/**
 * What is left, with its range when there is one: "450 g" or "≈ 450 g (440-460)".
 * A spread under 1 g reads as exact.
 */
export function rangeText(best: number | null | undefined, min?: number | null, max?: number | null): string {
  if (best == null || !Number.isFinite(best)) return "—";
  const b = Math.max(0, Math.round(best));
  if (min == null || max == null || max - min < 1) return `${b} g`;
  return `≈ ${b} g (${Math.max(0, Math.round(min))}-${Math.round(max)})`;
}

/** A spool's weight left as the chips show it. */
export function leftLabel(s: Pick<SpoolFacts, "remaining_weight" | "remaining_min" | "remaining_max">): string {
  return rangeText(s.remaining_weight, s.remaining_min, s.remaining_max);
}

/** "Loaded · HellV0 T0" / location / "—". */
export function whereLabel(s: SpoolFacts, loaded: LoadedAt[]): string {
  if (loaded.length) return `Loaded · ${loaded.map((l) => `${l.printer_name} ${l.label}`).join(", ")}`;
  return s.location || "—";
}
