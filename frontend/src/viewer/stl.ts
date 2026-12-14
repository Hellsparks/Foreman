/** A binary STL as a viewer {@link Scene}, its sunk faces in a second colour so debossed text reads. */
import type { Scene } from "./scene";

const EPS = 0.01;

type Rgb = [number, number, number];

const css = (c: Rgb) => `rgb(${c.map(Math.round).join(", ")})`;

/** The filament colour and the shade of it that marks sunk faces. */
export function swatchColours(hex: string | null): [string, string] {
  const n = hex && /^[0-9a-f]{6}/i.test(hex) ? parseInt(hex.slice(0, 6), 16) : null;
  // No colour on the filament: a neutral grey.
  let base: Rgb = n === null ? [140, 140, 140] : [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  // Black would be a silhouette on a dark stage.
  const top = Math.max(...base);
  if (top < 70) base = base.map((v) => v + (70 - top)) as Rgb;
  const dark = 0.2126 * base[0] + 0.7152 * base[1] + 0.0722 * base[2] < 128;
  const ink = base.map((v) => (dark ? v + (255 - v) * 0.5 : v * 0.45)) as Rgb;
  return [css(base), css(ink)];
}

export function parseStl(data: ArrayBuffer, hex: string | null): Scene {
  const view = new DataView(data);
  const count = data.byteLength >= 84 ? view.getUint32(80, true) : 0;
  if (!count || data.byteLength < 84 + count * 50) throw new Error("The server sent no 3D model.");

  const positions = new Float32Array(count * 9);
  let low = Infinity;
  let high = -Infinity;
  for (let t = 0; t < count; t++) {
    // 12 bytes of normal, then three vertices.
    const at = 84 + t * 50 + 12;
    for (let i = 0; i < 9; i++) positions[t * 9 + i] = view.getFloat32(at + i * 4, true);
    for (let v = 0; v < 3; v++) {
      const z = positions[t * 9 + v * 3 + 2];
      low = Math.min(low, z);
      high = Math.max(high, z);
    }
  }

  const surface: number[] = [];
  const sunk: number[] = [];
  for (let t = 0; t < count; t++) {
    const [a, b, c] = [2, 5, 8].map((i) => positions[t * 9 + i]);
    const floor = Math.abs(a - b) < EPS && Math.abs(a - c) < EPS && a > low + EPS && a < high - EPS;
    (floor ? sunk : surface).push(t * 3, t * 3 + 1, t * 3 + 2);
  }

  return {
    triangles: count,
    simplified: false,
    plates: [{ index: 1, name: "" }],
    meshes: [{ positions, groups: [new Uint32Array(surface), new Uint32Array(sunk)] }],
    parts: [{ mesh: 0, plate: 1, name: "", matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0], colours: swatchColours(hex) }],
  };
}
