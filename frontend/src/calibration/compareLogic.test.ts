import { describe, expect, it } from "vitest";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import type { ShakeTuneRunDetail } from "../api/types/ShakeTuneRunDetail";
import { assignSlots, blockedReason, defaultRuns, linesFor, peakOf, recommendedOf, toggleRun, TOTAL, trendPoints } from "./compareLogic";

const run = (id: number, over: Partial<ShakeTuneRun> = {}) =>
  ({
    id,
    printer_id: 1,
    kind: "shaper_x",
    has_curves: true,
    has_raw: true,
    is_baseline: false,
    ran_at: `2026-12-0${id}T10:00:00Z`,
    tags: [],
    note: null,
    metrics: { peak_hz: 40 + id, similarity: null, recommendations: [] },
    console: { similarity: null, recommendations: [] },
    ...over,
  }) as unknown as ShakeTuneRun;

const detail = (id: number, over: Partial<ShakeTuneRun> = {}): ShakeTuneRunDetail => ({
  run: run(id, over),
  maintenance_since_previous: [],
  curves: {
    freqs: [0, 50, 100],
    series: [
      { label: TOTAL, psd: [1, 4, 2], peaks: [50] },
      { label: "X", psd: [1, 2, 1], peaks: [] },
    ],
    shapers: [{ name: "mzv", vals: [1, 0.25, 0.5] }],
  },
});

describe("overlaying runs", () => {
  it("says why a run can't be drawn", () => {
    expect(blockedReason(run(1, { has_curves: false, has_raw: false }))).toBe("no raw data");
    expect(blockedReason(run(1, { has_curves: false, kind: "vibrations" }))).toBe("graph only");
    // Raw data pruned but curves kept: still drawable.
    expect(blockedReason(run(1, { has_raw: false }))).toBeNull();
  });

  it("overlays X and Y, and starts over for another family", () => {
    const runs = [run(1), run(2, { kind: "shaper_y" }), run(3, { kind: "belts" })];
    expect(toggleRun([1], 2, true, runs)).toEqual([1, 2]);
    expect(toggleRun([1, 2], 3, true, runs)).toEqual([3]);
    expect(toggleRun([1, 2], 1, false, runs)).toEqual([2]);
    const many = Array.from({ length: 9 }, (_, i) => run(i + 1));
    expect(toggleRun([1, 2, 3, 4, 5, 6, 7, 8], 9, true, many)).toEqual([2, 3, 4, 5, 6, 7, 8, 9]);
  });

  it("shows the newest X and Y before anything is picked", () => {
    const runs = [run(1), run(2, { kind: "shaper_y" }), run(3), run(4, { kind: "shaper_y", has_curves: false })];
    expect(defaultRuns(runs)).toEqual([3, 2]);
    expect(defaultRuns([run(5, { kind: "vibrations", has_curves: false })])).toEqual([5]);
  });

  it("keeps a run's colour when others leave", () => {
    const first = assignSlots(new Map(), [1, 2, 3]);
    const next = assignSlots(first, [3, 4, 1]);
    expect([next.get(1), next.get(3), next.get(4)]).toEqual([0, 2, 1]);
  });

  it("draws the picked curves and what the recommended shaper leaves", () => {
    const pick = { peak_hz: 50, similarity: null, recommendations: [{ role: "best", shaper: "MZV", freq_hz: 45, damping: 0.1 }] };
    const d = detail(1, { metrics: pick as ShakeTuneRun["metrics"] });
    const lines = linesFor([d], { series: new Set([TOTAL, "X"]), responses: true, normalise: true }, new Map([[1, 0]]));
    expect(lines.map((l) => [l.label, l.style, l.values[1]])).toEqual([
      [TOTAL, "main", 1],
      ["X", "part", 0.5],
      ["with MZV", "response", 0.25],
    ]);
    expect(linesFor([d], { series: new Set(["X"]), responses: false, normalise: false }, new Map()).map((l) => l.values[1])).toEqual([2]);
  });

  it("charts the peak and the recommended shaper over time", () => {
    const rec = (hz: number) => ({ peak_hz: 50, similarity: null, recommendations: [{ role: "best", shaper: "MZV", freq_hz: hz, damping: null }] });
    const all = [run(2, { metrics: rec(48) as ShakeTuneRun["metrics"] }), run(1)];
    expect(trendPoints(all, peakOf("shaper_x")).map((p) => p.value)).toEqual([41, 50]);
    expect(trendPoints(all, recommendedOf("shaper_x")).map((p) => p.value)).toEqual([48]);
  });
});
