/** The 3D view's binary model (`GET /api/library/files/{id}/model`); layout in `library/model.rs`. */

export interface ScenePlate {
  /** 1-based; 0 = objects standing outside every plate. */
  index: number;
  name: string;
  /** The project's filaments (1-based) this plate prints with, supports included; empty = not known. */
  filaments?: number[];
}

export interface SceneMesh {
  positions: Float32Array;
  groups: Uint32Array[];
}

export interface ScenePart {
  mesh: number;
  plate: number;
  name: string;
  /** 3MF order: `m00 m01 m02 m10 … m32` (row vectors). */
  matrix: number[];
  /** One per mesh group; null = the file names no colour. */
  colours: (string | null)[];
  /** One per mesh group: the project filament (1-based) it prints with; null = none. */
  filaments?: (number | null)[];
}

export interface Scene {
  triangles: number;
  simplified: boolean;
  plates: ScenePlate[];
  meshes: SceneMesh[];
  /** Empty for a sliced file with no model inside. */
  parts: ScenePart[];
}

interface Header extends Omit<Scene, "meshes"> {
  meshes: {
    vertices: number;
    positions_at: number;
    origin: [number, number, number];
    step: [number, number, number];
    groups: { indices_at: number; count: number }[];
  }[];
}

/** u16 per coordinate as two byte planes (low bytes, then high), scaled back to mm. */
function positions(bytes: Uint8Array, at: number, vertices: number, origin: number[], step: number[]): Float32Array {
  const n = vertices * 3;
  const lo = bytes.subarray(at, at + n);
  const hi = bytes.subarray(at + n, at + 2 * n);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i += 3) {
    out[i] = origin[0] + (lo[i] | (hi[i] << 8)) * step[0];
    out[i + 1] = origin[1] + (lo[i + 1] | (hi[i + 1] << 8)) * step[1];
    out[i + 2] = origin[2] + (lo[i + 2] | (hi[i + 2] << 8)) * step[2];
  }
  return out;
}

/** u32 as four byte planes. */
function indices(bytes: Uint8Array, at: number, count: number): Uint32Array {
  const [b0, b1, b2, b3] = [0, 1, 2, 3].map((b) => bytes.subarray(at + b * count, at + (b + 1) * count));
  const out = new Uint32Array(count);
  for (let i = 0; i < count; i++) out[i] = b0[i] | (b1[i] << 8) | (b2[i] << 16) | (b3[i] << 24);
  return out;
}

export function parseScene(data: ArrayBuffer): Scene {
  const view = new DataView(data);
  const magic = data.byteLength >= 8 ? String.fromCharCode(...new Uint8Array(data, 0, 4)) : "";
  if (magic !== "FVM2") throw new Error("The server sent no 3D model. Is it up to date?");
  const length = view.getUint32(4, true);
  const head = JSON.parse(new TextDecoder().decode(new Uint8Array(data, 8, length))) as Header;
  const bytes = new Uint8Array(data, 8 + length);
  return {
    ...head,
    meshes: head.meshes.map((m) => ({
      positions: positions(bytes, m.positions_at, m.vertices, m.origin, m.step),
      groups: m.groups.map((g) => indices(bytes, g.indices_at, g.count)),
    })),
  };
}

/** A part's 3MF matrix as the 16 arguments of three's row-major `Matrix4.set`. */
export function matrixArgs(m: number[]): number[] {
  return [m[0], m[3], m[6], m[9], m[1], m[4], m[7], m[10], m[2], m[5], m[8], m[11], 0, 0, 0, 1];
}

export const plateLabel = (p: ScenePlate) =>
  p.index === 0 ? "Off plate" : p.name ? `${p.index} · ${p.name}` : `Plate ${p.index}`;

/** The first plate with something on it. */
export function firstPlate(scene: Scene): number {
  return scene.plates.find((p) => scene.parts.some((x) => x.plate === p.index))?.index ?? 1;
}
