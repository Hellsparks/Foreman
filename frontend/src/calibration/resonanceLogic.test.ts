import { describe, expect, it } from "vitest";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import { excerpt, keyMetric, nearest, ticks } from "./resonanceLogic";

const run = (patch: Partial<ShakeTuneRun>): ShakeTuneRun => ({
  id: 1,
  printer_id: 1,
  kind: "shaper_x",
  stem: "s",
  ran_at: "2026-01-01T00:00:00Z",
  imported_at: "2026-01-01T00:00:00Z",
  source: "watched",
  params: { command: null, kinematics: null, max_freq: 200, klipper_version: null },
  console: { recommendations: [], similarity: null, mechanical_health: null, vibration_symmetry: null, lines: [] },
  metrics: { peak_hz: null, damping: null, similarity: null, mechanical_health: null },
  st_version: null,
  has_graph: true,
  has_raw: false,
  has_curves: false,
  tags: [],
  note: null,
  note_by: null,
  note_at: null,
  is_baseline: false,
  ...patch,
});

describe("resonance helpers", () => {
  it("shows the printer's figure first, else Foreman's, else nothing", () => {
    expect(keyMetric(run({}))).toBe("");
    expect(keyMetric(run({ metrics: { peak_hz: 52.34, damping: null, similarity: null, mechanical_health: null } }))).toBe("peak 52.3 Hz");
    expect(keyMetric(run({ kind: "belts", metrics: { peak_hz: null, damping: null, similarity: 91, mechanical_health: null } }))).toBe("91.0 % similar");
    expect(
      keyMetric(run({ console: { recommendations: [{ role: "best", shaper: "MZV", freq_hz: 52.4, damping: 0.07 }], similarity: null, mechanical_health: null, vibration_symmetry: null, lines: [] } })),
    ).toBe("MZV @ 52.4 Hz");
  });

  it("cuts long notes to one line", () => {
    expect(excerpt("tightened belts\nsecond line")).toBe("tightened belts");
    expect(excerpt("abcdefghij", 5)).toBe("abcd…");
    expect(excerpt(null)).toBe("");
  });

  it("picks round ticks and the closest bin", () => {
    expect(ticks(200)).toEqual([0, 50, 100, 150, 200]);
    expect(ticks(0)).toEqual([0]);
    expect(nearest([0, 10, 20], 14)).toBe(1);
    expect(nearest([0, 10, 20], 16)).toBe(2);
  });
});
