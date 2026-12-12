import { describe, expect, it } from "vitest";
import { leftLabel, rangeText } from "./spools";

describe("spool weight with its range", () => {
  it("shows a plain weight when there is no range", () => {
    expect(rangeText(450)).toBe("450 g");
    expect(rangeText(450, null, null)).toBe("450 g");
    expect(rangeText(450, 450, 450)).toBe("450 g");
    expect(rangeText(450, 449.6, 450.2)).toBe("450 g");
  });

  it("shows the best estimate and its ends when a range exists", () => {
    expect(rangeText(450, 440, 460)).toBe("≈ 450 g (440-460)");
    expect(leftLabel({ remaining_weight: 800, remaining_min: 790, remaining_max: 810 })).toBe("≈ 800 g (790-810)");
  });

  it("never shows a negative low end and copes with unknown weights", () => {
    expect(rangeText(5, -20, 12)).toBe("≈ 5 g (0-12)");
    expect(rangeText(null)).toBe("—");
    expect(leftLabel({ remaining_weight: null })).toBe("—");
  });
});
