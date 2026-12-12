/** AMS questions (doc 11 "identity"): which spool is in a slot. */
import { request } from "./client";
import type { AmsQuestion } from "./types/AmsQuestion";
import type { AmsWrite } from "./types/AmsWrite";
import type { AssignAmsSpool } from "./types/AssignAmsSpool";
import type { SetAmsWrite } from "./types/SetAmsWrite";
import type { SpoolFacts } from "./types/SpoolFacts";

export type { AmsQuestion, AmsWrite };

export const amsApi = {
  writeState: (printerId: number) => request<AmsWrite>("GET", `/api/printers/${printerId}/ams-write`),
  setWrite: (printerId: number, enabled: boolean) =>
    request<AmsWrite>("PUT", `/api/printers/${printerId}/ams-write`, { enabled } satisfies SetAmsWrite),
  question: (printerId: number, slot: number) => request<AmsQuestion>("GET", `/api/printers/${printerId}/ams/${slot}`),
  assign: (printerId: number, slot: number, spool_id: number, confirm_write?: boolean) =>
    request<SpoolFacts>("POST", `/api/printers/${printerId}/ams/${slot}/assign`, {
      spool_id,
      ...(confirm_write ? { confirm_write } : {}),
    } satisfies AssignAmsSpool),
};

/**
 * The question in a "this would write to the printer" refusal ("Set AMS 1 · slot 1 to
 * PLA #C12E1E?"), else `null`. Nothing has changed: send again with the confirmation.
 */
export function confirmWriteOf(e: unknown): string | null {
  return e instanceof Error && (e as Error & { code?: unknown }).code === "confirm_write" ? e.message : null;
}

export type AmsAsk = "new_spool" | "confirm" | "which" | "remain";

/** The question an Attention item asks about a slot (`ams_confirm:2` → confirm, slot 2). */
export function amsAskOf(kind: string): { ask: AmsAsk; slot: number } | null {
  const m = /^ams_(new_spool|confirm|which|remain):(\d+)$/.exec(kind);
  return m ? { ask: m[1] as AmsAsk, slot: Number(m[2]) } : null;
}

/** The `?ams=<printer>:<slot>` link to the New spool panel. */
export function amsParam(value: string | null): { printer: number; slot: number } | null {
  const m = /^(\d+):(\d+)$/.exec(value ?? "");
  return m ? { printer: Number(m[1]), slot: Number(m[2]) } : null;
}
