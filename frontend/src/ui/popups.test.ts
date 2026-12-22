// @vitest-environment jsdom
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { confirmDialog } from "./confirm";
import { monthGrid, parseValue, shift, shiftMonth, toValue, weekday } from "./dateLogic";
import { suggestionsFor } from "./SuggestInput";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

describe("dateLogic", () => {
  const day = (v: string) => parseValue(v)!;

  it("reads and writes YYYY-MM-DD, and rejects days that don't exist", () => {
    expect(toValue(day("2026-02-28"))).toBe("2026-02-28");
    expect(parseValue("2026-02-30")).toBeNull();
    expect(parseValue("")).toBeNull();
    expect(parseValue("28/02/2026")).toBeNull();
  });

  it("steps across months, years and leap days", () => {
    expect(toValue(shift(day("2026-12-31"), 1))).toBe("2027-01-01");
    expect(toValue(shift(day("2028-03-01"), -1))).toBe("2028-02-29");
    expect(toValue(shiftMonth(day("2026-01-31"), 1))).toBe("2026-02-28");
    expect(toValue(shiftMonth(day("2026-01-31"), -1))).toBe("2025-12-31");
  });

  it("grid: six Monday-first weeks around the month", () => {
    const grid = monthGrid(day("2026-12-22"));
    expect(grid).toHaveLength(6);
    expect(grid.every((w) => w.length === 7 && weekday(w[0]!) === 0)).toBe(true);
    expect(toValue(grid[0]![0]!)).toBe("2026-11-30");
    expect(grid.flat().map(toValue)).toContain("2026-12-31");
  });
});

describe("suggestionsFor", () => {
  it("filters while typing; shows everything when empty or already picked", () => {
    const all = ["Shelf A1", "Dry box", "Shelf A1", ""];
    expect(suggestionsFor(all, "")).toEqual(["Shelf A1", "Dry box"]);
    expect(suggestionsFor(all, "dry")).toEqual(["Dry box"]);
    expect(suggestionsFor(all, "dry box")).toEqual(["Shelf A1", "Dry box"]);
    expect(suggestionsFor(all, "rack")).toEqual([]);
  });
});

describe("confirmDialog", () => {
  afterEach(() => (document.body.innerHTML = ""));

  const open = async () => {
    let answer!: Promise<boolean>;
    await act(async () => {
      answer = confirmDialog({ title: "Delete part.gcode?", action: "Delete", danger: true });
    });
    const button = (name: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === name)!;
    return { answer, button };
  };

  it("resolves true on the action and false on Cancel, then takes itself away", async () => {
    for (const [name, expected] of [["Delete", true], ["Cancel", false]] as const) {
      const { answer, button } = await open();
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain("Delete part.gcode?");
      let got: boolean | undefined;
      await act(async () => {
        button(name).click();
        got = await answer;
      });
      expect(got).toBe(expected);
      expect(document.querySelector("dialog")).toBeNull();
    }
  });

  it("Escape means no", async () => {
    const { answer } = await open();
    let got: boolean | undefined;
    await act(async () => {
      document.querySelector("dialog")!.dispatchEvent(new Event("cancel", { cancelable: true }));
      got = await answer;
    });
    expect(got).toBe(false);
  });
});
