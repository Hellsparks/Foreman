import { describe, expect, it } from "vitest";
import type { ShakeTuneCompared } from "../api/types/ShakeTuneCompared";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import { assignSlots, baselineOf, blockedReason, BOTH, linesFor, previousOf, sharedRange, trendPoints, peakOf } from "./compareLogic";

const run = (id: number, over: Partial<ShakeTuneRun> = {}) =>
  ({ id, printer_id: 1, kind: "shaper_x", has_curves: true, has_raw: true, is_baseline: false, ran_at: `2026-12-0${id}T10:00:00Z`, tags: [], note: null, metrics: { peak_hz: 40 + id, similarity: null }, console: { similarity: null }, ...over }) as ShakeTuneRun;

const compared = (id: number, max: number, labels = ["X+Y+Z"]): ShakeTuneCompared => ({
  run: run(id),
  curves: { freqs: [0, max / 2, max], series: labels.map((label) => ({ label, psd: [1, 4, 2], peaks: [max / 2] })) },
});

describe("comparing runs", () => {
  it("says why a run can't be ticked", () => {
    expect(blockedReason(run(1, { has_curves: false, has_raw: false }), [])).toBe("no raw data");
    expect(blockedReason(run(1, { has_curves: false, kind: "vibrations" }), [])).toBe("graph only");
    expect(blockedReason(run(1, { kind: "belts" }), [run(2)])).toBe("another test");
    expect(blockedReason(run(9), [1, 2, 3, 4, 5, 6, 7, 8].map((i) => run(i)))).toBe("8 picked already");
    // Raw data pruned but curves kept: still comparable.
    expect(blockedReason(run(1, { has_raw: false }), [])).toBeNull();
  });

  it("keeps a run's style when others leave", () => {
    const first = assignSlots(new Map(), [1, 2, 3]);
    const next = assignSlots(first, [3, 4, 1]);
    expect([next.get(1), next.get(3), next.get(4)]).toEqual([0, 2, 1]);
  });

  it("clips to the shared range and normalises each line", () => {
    expect(sharedRange([compared(1, 120), compared(2, 200)])).toEqual({ max: 120, clipped: true });
    const lines = linesFor([compared(1, 120, ["Belt A", "Belt B"])], BOTH, new Map([[1, 0]]), true);
    expect(lines.map((l) => [l.label, l.second, l.values[1]])).toEqual([["Belt A", false, 1], ["Belt B", true, 1]]);
    expect(linesFor([compared(1, 120, ["Belt A", "Belt B"])], "Belt B", new Map(), false)[0].values[1]).toBe(4);
  });

  it("finds the baseline and the run before", () => {
    const all = [run(3), run(2, { has_curves: false }), run(1, { is_baseline: true })];
    expect(baselineOf(all[0], all)?.id).toBe(1);
    expect(previousOf(all[0], all)?.id).toBe(1);
    expect(previousOf(all[2], all)).toBeNull();
    expect(trendPoints(all, peakOf("shaper_x")).map((p) => p.value)).toEqual([41, 42, 43]);
  });
});
