import { describe, expect, it } from "vitest";
import { firstPlate, matrixArgs, parseScene, plateLabel } from "./scene";

/** One triangle, packed the way the server packs it. */
function blob(): ArrayBuffer {
  const header = {
    triangles: 1,
    simplified: false,
    plates: [
      { index: 1, name: "" },
      { index: 2, name: "Lid" },
    ],
    meshes: [{ vertices: 3, positions_at: 0, groups: [{ indices_at: 36, count: 3 }] }],
    parts: [{ mesh: 0, plate: 2, name: "a", matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 5, 6, 7], colours: ["#ff0000"] }],
  };
  let json = JSON.stringify(header);
  while ((8 + json.length) % 4) json += " ";
  const out = new ArrayBuffer(8 + json.length + 48);
  const bytes = new Uint8Array(out);
  bytes.set(new TextEncoder().encode("FVM1"));
  new DataView(out).setUint32(4, json.length, true);
  bytes.set(new TextEncoder().encode(json), 8);
  new Float32Array(out, 8 + json.length, 9).set([0, 0, 0, 1, 0, 0, 0, 1, 0]);
  new Uint32Array(out, 8 + json.length + 36, 3).set([0, 1, 2]);
  return out;
}

describe("3D view model", () => {
  it("reads the buffers the header points at", () => {
    const s = parseScene(blob());
    expect([...s.meshes[0].positions]).toEqual([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    expect([...s.meshes[0].groups[0]]).toEqual([0, 1, 2]);
    expect(firstPlate(s)).toBe(2);
    expect(s.plates.map(plateLabel)).toEqual(["Plate 1", "2 · Lid"]);
  });

  it("turns a 3MF matrix into a row-major one", () => {
    expect(matrixArgs([1, 0, 0, 0, 1, 0, 0, 0, 1, 5, 6, 7])).toEqual([1, 0, 0, 5, 0, 1, 0, 6, 0, 0, 1, 7, 0, 0, 0, 1]);
  });

  it("refuses anything else", () => {
    expect(() => parseScene(new ArrayBuffer(2))).toThrow();
  });
});
