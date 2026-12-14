/** Failure rate over time: the server's per-day counts, grouped for the chart. */
import type { FailDayStat } from "../api/types/FailDayStat";

export interface Bucket {
  /** First and last day, `YYYY-MM-DD` (UTC). */
  from: string;
  to: string;
  failed: number;
  jobs: number;
}

const DAY = 86_400_000;

/** Days per column: daily up to a month, weekly up to a quarter, then monthly-ish. */
export function bucketDays(days: number): number {
  if (days <= 31) return 1;
  return days <= 120 ? 7 : 31;
}

/** Columns covering the last `days` days, oldest first. */
export function buckets(rows: FailDayStat[], days: number, now = Date.now()): Bucket[] {
  const size = bucketDays(days);
  const count = Math.ceil(days / size);
  const today = Math.floor(now / DAY);
  const day = (n: number) => new Date(n * DAY).toISOString().slice(0, 10);
  const out: Bucket[] = Array.from({ length: count }, (_, i) => {
    const last = today - (count - 1 - i) * size;
    return { from: day(last - size + 1), to: day(last), failed: 0, jobs: 0 };
  });
  for (const r of rows) {
    const age = today - Math.floor(Date.parse(`${r.date}T00:00:00Z`) / DAY);
    // The period starts mid-day, so its first day can fall just past the oldest column.
    const i = count - 1 - Math.min(count - 1, Math.max(0, Math.floor(age / size)));
    out[i].failed += r.failed;
    out[i].jobs += r.jobs;
  }
  return out;
}
