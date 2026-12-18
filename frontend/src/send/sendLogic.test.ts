import { describe, expect, it } from "vitest";
import type { LoadCandidate } from "../api/types/LoadCandidate";
import { ACTIONS, GROUP, result, VERDICTS as ALL } from "./fixtures";
import { fitSummary, fixLabel, fleetQueue, groupRows, outcome, partSize, plan, plateThumb, rowButtons, spoolOptions } from "./sendLogic";

describe("plateThumb", () => {
  it("asks for the picked plate's own picture", () => {
    expect(plateThumb("/api/library/files/7/thumb?v=ab", 3)).toBe("/api/library/files/7/thumb?v=ab&plate=3");
    expect(plateThumb("/api/library/files/7/thumb?v=ab", 1)).toBe("/api/library/files/7/thumb?v=ab");
    expect(plateThumb(null, 2)).toBeNull();
  });
});

describe("groupRows", () => {
  it("puts each printer in the group the server gave it", () => {
    const g = groupRows(ALL.map((v, i) => result(i + 1, v)));
    expect(g.now.map((r) => r.verdict)).toEqual(["ready", "plate", "busy"]);
    expect(g.fix.map((r) => r.verdict)).toEqual(["material", "no_spool", "offline", "not_enough"]);
    expect(g.cannot.map((r) => r.verdict)).toEqual(["too_big", "nozzle", "unsupported", "cloud_only", "gcode", "macros"]);
  });

  it("reads result.group, not the verdict", () => {
    // If the server ever moved a verdict, the UI follows without a change here.
    const g = groupRows([result(1, "busy", { group: "cannot" })]);
    expect(g.cannot).toHaveLength(1);
    expect(g.now).toHaveLength(0);
  });
});

describe("rowButtons", () => {
  it("offers exactly what result.actions allows outside the cannot group", () => {
    for (const v of ALL.filter((x) => GROUP[x] !== "cannot")) {
      const b = rowButtons(result(1, v));
      expect(b.includes("print_now"), v).toBe(ACTIONS[v].print_now);
      expect(b.includes("queue"), v).toBe(ACTIONS[v].queue);
    }
  });

  it("never shows a button the actions forbid, whatever the group", () => {
    const none = { print_now: false, needs_plate_confirm: false, queue: false };
    expect(rowButtons(result(1, "ready", { actions: none }))).toEqual([]);
  });

  it("shows reason only in the cannot group (too big, wrong nozzle, watch-only)", () => {
    for (const v of ALL.filter((x) => GROUP[x] === "cannot")) expect(rowButtons(result(1, v)), v).toEqual([]);
  });

  it("names the inline spool fix", () => {
    expect(fixLabel("no_spool")).toBe("Load spool…");
    expect(fixLabel("material")).toBe("Swap spool…");
    expect(fixLabel("not_enough")).toBe("Swap spool…");
    expect(fixLabel("ready")).toBeNull();
  });
});

describe("fleetQueue", () => {
  it("is on when any printer could ever take the file", () => {
    expect(fleetQueue([result(1, "too_big"), result(2, "busy")])).toEqual({ enabled: true, reason: null });
  });
  it("is off, with why, when nothing fits", () => {
    const f = fleetQueue([result(1, "too_big"), result(2, "nozzle"), result(3, "unsupported")]);
    expect(f.enabled).toBe(false);
    expect(f.reason).toMatch(/can ever take/);
  });
  it("is off with no printers", () => {
    expect(fleetQueue([]).enabled).toBe(false);
  });
});

describe("fitSummary", () => {
  it("counts printers that can take it", () => {
    expect(fitSummary({ now: 1, fix: 0 }).text).toBe("1 printer can take it");
    expect(fitSummary({ now: 3, fix: 1 }).text).toBe("3 printers can take it");
    expect(fitSummary({ now: 0, fix: 2 }).text).toBe("2 printers after a spool load");
    expect(fitSummary({ now: 0, fix: 0 })).toEqual({ text: "no printer can take it", tone: "bad" });
  });
});

describe("plan (N copies = N jobs)", () => {
  it("print now starts one and queues the rest on the same printer", () => {
    expect(plan("print_now", 4, 3)).toEqual([
      { mode: "print_now", printer_id: 4 },
      { mode: "queue", printer_id: 4 },
      { mode: "queue", printer_id: 4 },
    ]);
  });
  it("queue and fleet queue add N items", () => {
    expect(plan("queue", 2, 2)).toEqual([
      { mode: "queue", printer_id: 2 },
      { mode: "queue", printer_id: 2 },
    ]);
    expect(plan("fleet_queue", null, 2)).toEqual([{ mode: "fleet_queue" }, { mode: "fleet_queue" }]);
  });
  it("never plans zero jobs", () => {
    expect(plan("queue", 1, 0)).toHaveLength(1);
  });
});

describe("outcome", () => {
  it("links to the printer after print now, to the queue after a queue", () => {
    const p = outcome("print_now", "cube.gcode", { id: 1, name: "HellV0" }, 2, 2);
    expect(p.text).toBe("Printing cube.gcode on HellV0 · 1 more copy queued");
    expect(p.link).toEqual({ to: "/printer/1", label: "Open HellV0" });
    const q = outcome("fleet_queue", "cube.gcode", null, 1, 1);
    expect(q.text).toBe("Queued cube.gcode in the fleet queue");
    expect(q.link.to).toBe("/jobs");
  });
  it("says when only some copies went", () => {
    expect(outcome("queue", "a.gcode", { id: 2, name: "V0" }, 1, 3).text).toBe("Queued a.gcode in V0's queue (1 of 3 sent)");
  });
});

describe("spoolOptions", () => {
  const cand = (id: number, material: string | null, blocked = false): LoadCandidate =>
    ({
      spool: { id, name: `S${id}`, vendor: null, material, modifier: null, color_hex: "112233", multi_color_hexes: [], multi_color_direction: null, remaining_weight: 500 },
      loaded: [],
      warnings: [],
      blocked,
    }) as unknown as LoadCandidate;

  it("offers the file's material only, never a blocked spool", () => {
    const o = spoolOptions([cand(1, "PLA"), cand(2, "PETG"), cand(3, "pla"), cand(4, "PLA", true)], "PLA");
    expect(o.map((x) => x.id)).toEqual([1, 3]);
    expect(o[0]).toMatchObject({ name: "#1 S1", material: "PLA", colours: ["112233"], grams_left: 500 });
  });
});

describe("re-slice wording", () => {
  it("says a re-slice helps when only slices for other printers block it", () => {
    const f = fleetQueue([result(1, "gcode"), result(2, "macros")]);
    expect(f).toEqual({ enabled: false, reason: "No printer can take this file as it is. Re-slice for one of them." });
  });
  it("shows the part's footprint, not the bed it was made for", () => {
    expect(partSize({ part: { min_x: 95, min_y: 100, max_x: 155, max_y: 150 } })).toBe("60 × 50 mm");
    expect(partSize({ part: null })).toBe("—");
  });
});
