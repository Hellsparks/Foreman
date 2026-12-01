import { describe, expect, it } from "vitest";
import { matchesFilament, swatchBackground } from "./filamentPickerLogic";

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
});
