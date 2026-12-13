import { describe, expect, it } from "vitest";
import { angles, FACETS, project } from "./cube";

describe("navigation cube", () => {
  it("has 6 faces, 12 edges and 8 corners", () => {
    const count = (kind: string) => FACETS.filter((f) => f.kind === kind).length;
    expect([count("face"), count("edge"), count("corner")]).toEqual([6, 12, 8]);
    expect(new Set(FACETS.map((f) => f.name)).size).toBe(26);
  });

  it("reads each label upright and unmirrored when looked at head-on", () => {
    for (const facet of FACETS.filter((f) => f.text)) {
      const { alpha, beta } = angles(facet.normal);
      const view = project(alpha, beta);
      const right = view.flat(facet.text!.right);
      const down = view.flat(facet.text!.down);
      expect(view.visible(facet.normal), facet.name).toBe(true);
      expect(right[0], facet.name).toBeGreaterThan(0.99);
      expect(down[1], facet.name).toBeGreaterThan(0.99);
    }
  });

  it("looks from the front with the printer's right to the right", () => {
    const front = FACETS.find((f) => f.name === "front")!;
    const { alpha, beta } = angles(front.normal);
    expect(project(alpha, beta).flat([1, 0, 0])[0]).toBeGreaterThan(0.99);
  });
});
