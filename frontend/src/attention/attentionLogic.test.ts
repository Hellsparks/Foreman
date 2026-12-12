import { describe, expect, it } from "vitest";
import { ATTENTION_PREFIX } from "../api/maintenance";
import { relTime } from "../ui/relTime";
import type { SpoolRow } from "../api/spools";
import { amsAskOf, amsParam } from "../api/ams";
import { attentionTone,attentionWord, groupsOf, isService, serviceTask, spoolPickOptions } from "./attentionLogic";

describe("attentionLogic", () => {
  it("names and tones", () => {
    expect(attentionWord("print_finished")).toBe("Clear plate");
    expect(attentionWord(`${ATTENTION_PREFIX}7`)).toBe("Service");
    expect(attentionTone("error")).toBe("bad");
    expect(attentionTone("offline")).toBe("off");
    expect(isService(`${ATTENTION_PREFIX}7`)).toBe(true);
    expect(serviceTask(`${ATTENTION_PREFIX}7`)).toBe("7");
  });
  it("groups for the filter", () => {
    expect(groupsOf(["error", "print_finished", "error", `${ATTENTION_PREFIX}1`])).toEqual([
      { group: "Error", n: 2 },
      { group: "Clear plate", n: 1 },
      { group: "Service", n: 1 },
    ]);
  });
});

describe("filament usage items", () => {
  const spool = (id: number, last: string | null, over: Record<string, unknown> = {}) =>
    ({
      spool: {
        id,
        name: `Spool ${id}`,
        vendor: "Acme",
        material: "PLA",
        modifier: null,
        color_hex: "112233",
        multi_color_hexes: [],
        multi_color_direction: null,
        remaining_weight: 450,
        remaining_min: 440,
        remaining_max: 460,
        archived: false,
        last_used: last,
        ...over,
      },
      loaded: [],
    }) as unknown as SpoolRow;

  it("is a Filament chip", () => {
    expect(attentionWord("usage_attribute:42")).toBe("Filament");
    expect(attentionWord("usage_wide:7")).toBe("Filament");
    expect(attentionWord("usage_point_at_foreman")).toBe("Filament");
    expect(attentionWord("ams_confirm:2")).toBe("Filament");
    expect(amsAskOf("ams_new_spool:0")).toEqual({ ask: "new_spool", slot: 0 });
    expect(amsAskOf("ams_which:13")).toEqual({ ask: "which", slot: 13 });
    expect(amsAskOf("usage_wide:7")).toBeNull();
    expect(amsParam("4:2")).toEqual({ printer: 4, slot: 2 });
    expect(amsParam("x")).toBeNull();
  });

  it("offers live spools, the most recently used first, with their range", () => {
    const o = spoolPickOptions([
      spool(1, "2026-12-01T10:00:00Z"),
      spool(2, "2026-12-09T10:00:00Z"),
      spool(3, null, { archived: true }),
    ]);
    expect(o.map((x) => x.id)).toEqual([2, 1]);
    expect(o[0]).toMatchObject({ name: "#2 Spool 2", material: "PLA", grams_left: 450, grams_min: 440, grams_max: 460, colours: ["112233"] });
  });
});

describe("relTime", () => {
  const now = Date.parse("2026-11-12T12:00:00Z");
  it("is relative for recent times", () => {
    expect(relTime("2026-11-12T11:59:50Z", now)).toBe("just now");
    expect(relTime("2026-11-12T11:56:00Z", now)).toBe("4 min ago");
    expect(relTime("2026-11-12T09:00:00Z", now)).toBe("3 h ago");
    expect(relTime("2026-11-10T12:00:00Z", now)).toBe("2 d ago");
    expect(relTime(null, now)).toBe("");
    expect(relTime("nope", now)).toBe("");
  });
});
