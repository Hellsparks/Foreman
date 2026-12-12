/** Filament usage (doc 11): error margins, reweigh thresholds, which-spool answers. */
import { request } from "./client";
import type { UsageSettings } from "./types/UsageSettings";

export type { UsageSettings };

/** Attention kinds the usage engine raises (`kind:<id>` for the per-job / per-spool ones). */
export const ATTRIBUTE_PREFIX = "usage_attribute:";
export const WIDE_PREFIX = "usage_wide:";
export const POINT_AT_FOREMAN = "usage_point_at_foreman";

export const usageApi = {
  settings: () => request<UsageSettings>("GET", "/api/settings/usage"),
  setSettings: (s: UsageSettings) => request<UsageSettings>("PUT", "/api/settings/usage", s),
  /** A print started outside Foreman: which spool it used and roughly how much. */
  attribute: (jobId: number, spool_id: number, grams: number) =>
    request<void>("POST", `/api/jobs/${jobId}/attribute`, { spool_id, grams }),
};

/** Whole-percent text for a 0–1 share ("0.05" → "5"). */
export function percentText(share: number): string {
  return String(Math.round(share * 1000) / 10);
}

/** The reverse, for the form: "5" → 0.05; null when it is not a number from 0 to 100. */
export function shareOf(text: string): number | null {
  const n = Number(text);
  if (text.trim() === "" || !Number.isFinite(n) || n < 0 || n > 100) return null;
  return n / 100;
}

/** The job an attribution item is about (`usage_attribute:42` → 42). */
export function attributeJobOf(kind: string): number | null {
  if (!kind.startsWith(ATTRIBUTE_PREFIX)) return null;
  const n = Number(kind.slice(ATTRIBUTE_PREFIX.length));
  return Number.isInteger(n) ? n : null;
}

/** The spool a wide-range item is about (`usage_wide:7` → 7). */
export function wideSpoolOf(kind: string): number | null {
  if (!kind.startsWith(WIDE_PREFIX)) return null;
  const n = Number(kind.slice(WIDE_PREFIX.length));
  return Number.isInteger(n) ? n : null;
}
