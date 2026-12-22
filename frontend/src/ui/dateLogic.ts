/** Calendar arithmetic for ui/DateField. Dates are "YYYY-MM-DD" strings, never instants. */

export interface Day {
  y: number;
  /** 0–11 */
  m: number;
  d: number;
}

const pad = (n: number, w = 2) => String(n).padStart(w, "0");

export const toValue = ({ y, m, d }: Day): string => `${pad(y, 4)}-${pad(m + 1)}-${pad(d)}`;

export function parseValue(v: string): Day | null {
  const r = /^(\d{4})-(\d{2})-(\d{2})$/.exec(v);
  if (!r) return null;
  const day = { y: Number(r[1]), m: Number(r[2]) - 1, d: Number(r[3]) };
  return toValue(shift(day, 0)) === v ? day : null;
}

/** `days` later (or earlier). Noon, so a clock change never moves the date. */
export function shift({ y, m, d }: Day, days: number): Day {
  const t = new Date(y, m, d + days, 12);
  return { y: t.getFullYear(), m: t.getMonth(), d: t.getDate() };
}

/** The same day `months` later, held to that month's last day (31 Jan → 28 Feb). */
export function shiftMonth({ y, m, d }: Day, months: number): Day {
  const first = new Date(y, m + months, 1, 12);
  const last = new Date(first.getFullYear(), first.getMonth() + 1, 0, 12).getDate();
  return { y: first.getFullYear(), m: first.getMonth(), d: Math.min(d, last) };
}

/** Days since Monday (0 = Monday). */
export const weekday = ({ y, m, d }: Day): number => (new Date(y, m, d, 12).getDay() + 6) % 7;

/** Six Monday-first weeks that cover the month `day` is in. */
export function monthGrid(day: Day): Day[][] {
  const first = { ...day, d: 1 };
  const start = shift(first, -weekday(first));
  return Array.from({ length: 6 }, (_, w) => Array.from({ length: 7 }, (_, i) => shift(start, w * 7 + i)));
}
