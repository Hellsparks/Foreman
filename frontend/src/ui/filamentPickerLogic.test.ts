import { describe, expect, it } from "vitest";
import { gramsText, matchesFilament, swatchBackground } from "./filamentPickerLogic";

const f = { id: 1, name: "Dark Grey", vendor: "Prusament", material: "PETG", colours: ["333333"] };

describe("filament picker", () => {
  it("filters by name, material and vendor, every word", () => {
    expect(matchesFilament(f, "")).toBe(true);
    expect(matchesFilament(f, "grey")).toBe(true);
    expect(matchesFilament(f, "petg")).toBe(true);
    expect(matchesFilament(f, "prusa grey")).toBe(true);
    expect(matchesFilament(f, "pla")).toBe(false);
    expect(matchesFilament(f, "prusa pla")).toBe(false);
  });

  it("draws solid, segments or a gradient", () => {
    expect(swatchBackground([])).toBeNull();
    expect(swatchBackground(["ff0000"])).toBe("#ff0000");
    expect(swatchBackground(["#ff0000", "0000ff"], "coaxial")).toBe(
      "linear-gradient(90deg, #ff0000 0.00% 50.00%, #0000ff 50.00% 100.00%)",
    );
    expect(swatchBackground(["ff0000", "0000ff"], "longitudinal")).toBe("linear-gradient(90deg, #ff0000, #0000ff)");
    expect(swatchBackground(["ff0000", "0000ff"])).toContain("50.00%");
  });

  it("says no spool instead of 0 g", () => {
    expect(gramsText(0, 0)).toBe("no spool");
    expect(gramsText(null, 0)).toBe("no spool");
    expect(gramsText(0, 1)).toBe("0 g");
    expect(gramsText(-0.2, 2)).toBe("0 g");
    expect(gramsText(null, null)).toBeNull();
    expect(gramsText(750)).toBe("750 g");
  });

  it("shows a spool's range next to its best estimate", () => {
    expect(gramsText(450, 1, 440, 460)).toBe("≈ 450 g (440-460)");
    expect(gramsText(1450, 1, 1440, 1460)).toBe("≈ 1,450 g (1,440-1,460)");
    expect(gramsText(450, 1, 450, 450)).toBe("450 g");
    expect(gramsText(450, 1, null, null)).toBe("450 g");
  });
});
