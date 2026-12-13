import { describe, expect, it } from "vitest";
import { buckets } from "./failureBuckets";

const now = Date.parse("2026-12-14T12:00:00Z");
const row = (date: string, failed: number, jobs: number) => ({ printer_id: 1, date, failed, jobs });

describe("failure buckets", () => {
  it("has one column per day for a week, newest last", () => {
    const b = buckets([row("2026-12-14", 1, 2), row("2026-12-08", 0, 3)], 7, now);
    expect(b.map((x) => x.jobs)).toEqual([3, 0, 0, 0, 0, 0, 2]);
    expect(b[6]).toEqual({ from: "2026-12-14", to: "2026-12-14", failed: 1, jobs: 2 });
  });

  it("groups a quarter by week and keeps the period's first day", () => {
    const b = buckets([row("2026-09-15", 1, 1), row("2026-12-09", 1, 1), row("2026-12-10", 0, 1)], 90, now);
    expect(b).toHaveLength(13);
    expect(b[0].jobs).toBe(1);
    expect(b[12]).toMatchObject({ from: "2026-12-08", to: "2026-12-14", failed: 1, jobs: 2 });
  });
});
