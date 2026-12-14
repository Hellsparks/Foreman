import { describe, expect, it } from "vitest";
import type { ShakeTuneRun } from "../api/types/ShakeTuneRun";
import { compact, excerpt, keyMetric, nearest, ticks } from "./resonanceLogic";

const metrics = (patch: Partial<ShakeTuneRun["metrics"]>): ShakeTuneRun["metrics"] => ({
  peak_hz: null,
  damping: null,
  similarity: null,
  mechanical_health: null,
  shapers: [],
  recommendations: [],
  scv: null,
  scv_assumed: false,
  version: 2,
  ...patch,
});

const run = (patch: Partial<ShakeTuneRun>): ShakeTuneRun => ({
  id: 1,
  printer_id: 1,
  kind: "shaper_x",
  stem: "s",
  ran_at: "2026-01-01T00:00:00Z",
  imported_at: "2026-01-01T00:00:00Z",
  source: "watched",
  params: { command: null, kinematics: null, max_freq: 200, klipper_version: null, scv: null },
  console: { recommendations: [], similarity: null, mechanical_health: null, vibration_symmetry: null, lines: [] },
  metrics: metrics({}),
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
    expect(keyMetric(run({ metrics: metrics({ peak_hz: 52.34 }) }))).toBe("peak 52.3 Hz");
    expect(keyMetric(run({ kind: "belts", metrics: metrics({ similarity: 91 }) }))).toBe("91.0 % similar");
    expect(keyMetric(run({ metrics: metrics({ recommendations: [{ role: "best", shaper: "EI", freq_hz: 84.6, damping: null }] }) }))).toBe("EI @ 84.6 Hz");
    expect(
      keyMetric(run({ console: { recommendations: [{ role: "best", shaper: "MZV", freq_hz: 52.4, damping: 0.07 }], similarity: null, mechanical_health: null, vibration_symmetry: null, lines: [] } })),
    ).toBe("MZV @ 52.4 Hz");
  });

  it("cuts long notes to one line", () => {
    expect(excerpt("tightened belts\nsecond line")).toBe("tightened belts");
    expect(excerpt("abcdefghij", 5)).toBe("abcd…");
    expect(excerpt(null)).toBe("");
  });

  it("writes large figures with k and M, never as exponents", () => {
    expect([0, 0.05, 950, 5000, 65000, 8912, 1.25e6].map(compact)).toEqual(["0", "0.05", "950", "5k", "65k", "8.91k", "1.25M"]);
  });

  it("picks round ticks and the closest bin", () => {
    expect(ticks(200)).toEqual([0, 50, 100, 150, 200]);
    expect(ticks(0)).toEqual([0]);
    expect(nearest([0, 10, 20], 14)).toBe(1);
    expect(nearest([0, 10, 20], 16)).toBe(2);
  });
});
