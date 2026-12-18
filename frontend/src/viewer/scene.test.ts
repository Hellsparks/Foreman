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
    // Quantized: x and y over 0..65535 steps of 1/65535 mm, from x = 10.
    meshes: [
      { vertices: 3, positions_at: 0, origin: [10, 0, 5], step: [1 / 65535, 1 / 65535, 0], groups: [{ indices_at: 20, count: 3 }] },
    ],
    parts: [{ mesh: 0, plate: 2, name: "a", matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 5, 6, 7], colours: ["#ff0000"] }],
  };
  let json = JSON.stringify(header);
  while ((8 + json.length) % 4) json += " ";
  const out = new ArrayBuffer(8 + json.length + 32);
  const bytes = new Uint8Array(out);
  bytes.set(new TextEncoder().encode("FVM2"));
  new DataView(out).setUint32(4, json.length, true);
  bytes.set(new TextEncoder().encode(json), 8);
  const q = [0, 0, 0, 65535, 0, 0, 0, 65535, 0];
  const at = 8 + json.length;
  // Low byte plane, high byte plane, padded to 20; then the indices' four byte planes.
  bytes.set(q.map((v) => v & 255), at);
  bytes.set(q.map((v) => v >> 8), at + 9);
  bytes.set([0, 1, 258 & 255, 0, 0, 258 >> 8, 0, 0, 0, 0, 0, 0], at + 20);
  return out;
}

describe("3D view model", () => {
  it("reads the buffers the header points at", () => {
    const s = parseScene(blob());
    expect([...s.meshes[0].positions]).toEqual([10, 0, 5, 11, 0, 5, 10, 1, 5]);
    expect([...s.meshes[0].groups[0]]).toEqual([0, 1, 258]);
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
