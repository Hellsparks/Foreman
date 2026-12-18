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
  meshes: { vertices: number; positions_at: number; groups: { indices_at: number; count: number }[] }[];
}

export function parseScene(data: ArrayBuffer): Scene {
  const view = new DataView(data);
  const magic = data.byteLength >= 8 ? String.fromCharCode(...new Uint8Array(data, 0, 4)) : "";
  if (magic !== "FVM1") throw new Error("The server sent no 3D model. Is it up to date?");
  const length = view.getUint32(4, true);
  const head = JSON.parse(new TextDecoder().decode(new Uint8Array(data, 8, length))) as Header;
  // The server pads the header so the buffers are 4-byte aligned (little-endian).
  const base = 8 + length;
  return {
    ...head,
    meshes: head.meshes.map((m) => ({
      positions: new Float32Array(data, base + m.positions_at, m.vertices * 3),
      groups: m.groups.map((g) => new Uint32Array(data, base + g.indices_at, g.count)),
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
