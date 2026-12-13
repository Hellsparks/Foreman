/** Job history + stats API (task 3.6). */
import { request } from "./client";
import type { FailCategory } from "./types/FailCategory";
import type { Job } from "./types/Job";
import type { JobList } from "./types/JobList";
import type { JobOutcome } from "./types/JobOutcome";
import type { JobStats } from "./types/JobStats";

export type { FailCategory, Job, JobList, JobOutcome, JobStats };

export interface HistoryFilter {
  printer_id?: number | null;
  from?: string;
  to?: string;
  material?: string;
  spool_id?: number | null;
  /** good | failed | cancelled | unrated | running | all */
  outcome?: string;
  q?: string;
  limit?: number;
}

function qs(params: Record<string, string | number | null | undefined>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  }
  const s = p.toString();
  return s ? `?${s}` : "";
}

/** The failure taxonomy, in the order the buttons show it. */
export const FAIL_CATEGORIES: [FailCategory, string][] = [
  ["adhesion", "Adhesion"],
  ["warping", "Warping"],
  ["spaghetti", "Spaghetti"],
  ["layer_shift", "Layer shift"],
  ["under_extrusion", "Clog / under-extrusion"],
  ["filament", "Filament runout / tangle"],
  ["power_connection", "Power / connection"],
  ["user_cancel", "Stopped by me"],
  ["other", "Other"],
];

export function failLabel(c: FailCategory | null): string {
  return FAIL_CATEGORIES.find(([k]) => k === c)?.[1] ?? "No reason given";
}

export const jobs = {
  list: (f: HistoryFilter = {}) => request<JobList>("GET", `/api/jobs${qs({ ...f })}`),
  get: (id: number) => request<Job>("GET", `/api/jobs/${id}`),
  rate: (id: number, outcome: JobOutcome, fail_reason?: string | null, fail_category?: FailCategory) =>
    request<Job>("PATCH", `/api/jobs/${id}`, { outcome, fail_reason: fail_reason ?? null, fail_category }),
  remove: (id: number) => request<void>("DELETE", `/api/jobs/${id}`),
  stats: (from?: string, to?: string, printer_id?: number) =>
    request<JobStats>("GET", `/api/jobs/stats${qs({ from, to, printer_id })}`),
};
