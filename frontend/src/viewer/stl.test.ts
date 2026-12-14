import { describe, expect, it } from "vitest";
import { parseStl, swatchColours } from "./stl";

/** A binary STL of flat triangles, one per height. */
function stl(heights: number[]): ArrayBuffer {
  const data = new ArrayBuffer(84 + heights.length * 50);
  const view = new DataView(data);
  view.setUint32(80, heights.length, true);
  heights.forEach((z, t) => {
    for (let v = 0; v < 3; v++) view.setFloat32(84 + t * 50 + 12 + v * 12 + 8, z, true);
  });
  return data;
}

describe("parseStl", () => {
  it("puts the sunk faces in their own group, not the top or bottom", () => {
    const scene = parseStl(stl([0, 3, 2.4]), "ff0000");
    expect(scene.triangles).toBe(3);
    expect(scene.meshes[0].groups.map((g) => g.length)).toEqual([6, 3]);
  });

  it("refuses a short file", () => {
    expect(() => parseStl(new ArrayBuffer(10), null)).toThrow();
  });

  it("marks light filament darker and dark filament lighter", () => {
    expect(swatchColours("ffffff")).toEqual(["rgb(255, 255, 255)", "rgb(115, 115, 115)"]);
    expect(swatchColours("000000")).toEqual(["rgb(70, 70, 70)", "rgb(163, 163, 163)"]);
  });
});
