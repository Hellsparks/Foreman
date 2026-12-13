/** The chamfered navigation cube: its 26 facets and how the camera sees them. */

export type Vec = [number, number, number];

export interface Facet {
  /** Where the camera sits, from the target, when this facet is clicked (Y up). */
  normal: Vec;
  points: Vec[];
  kind: "face" | "edge" | "corner";
  name: string;
  /** Faces only: which way the label reads right and down. */
  text?: { right: Vec; down: Vec };
}

const C = 0.72; // where a face ends: the rest of the half-size is chamfer

// The viewer's world has Y up, and the printer's front (-Y) at world -Z.
const NAMES: [string, string][] = [
  ["left", "right"],
  ["bottom", "top"],
  ["front", "back"],
];

const dot = (a: Vec, b: Vec) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
/** Left-handed, as Babylon's camera. */
const cross = (a: Vec, b: Vec): Vec => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a: Vec): Vec => {
  const length = Math.hypot(...a) || 1;
  return [a[0] / length, a[1] / length, a[2] / length];
};

/** A vector from (axis, value) pairs. */
const vec = (...parts: [number, number][]): Vec => {
  const v: Vec = [0, 0, 0];
  for (const [axis, value] of parts) v[axis] = value;
  return v;
};

function build(): Facet[] {
  const facets: Facet[] = [];
  const signs = [-1, 1];
  const name = (axis: number, s: number) => NAMES[axis][s < 0 ? 0 : 1];
  for (let a = 0; a < 3; a++) {
    const [b, c] = [0, 1, 2].filter((i) => i !== a);
    for (const s of signs) {
      const normal = vec([a, s]);
      const up: Vec = a === 1 ? [0, 0, s] : [0, 1, 0];
      facets.push({
        kind: "face",
        normal,
        name: name(a, s),
        points: [
          [-C, -C],
          [C, -C],
          [C, C],
          [-C, C],
        ].map(([u, v]) => vec([a, s], [b, u], [c, v])),
        text: { right: cross(up, [-normal[0], -normal[1], -normal[2]]), down: [-up[0], -up[1], -up[2]] },
      });
    }
  }
  // Edges: the strip between the faces of axes a and b, running along k.
  for (const [a, b, k] of [
    [0, 1, 2],
    [0, 2, 1],
    [1, 2, 0],
  ]) {
    for (const sa of signs) {
      for (const sb of signs) {
        facets.push({
          kind: "edge",
          normal: unit(vec([a, sa], [b, sb])),
          name: `${name(a, sa)} ${name(b, sb)}`,
          points: [vec([a, sa], [b, sb * C], [k, -C]), vec([a, sa], [b, sb * C], [k, C]), vec([a, sa * C], [b, sb], [k, C]), vec([a, sa * C], [b, sb], [k, -C])],
        });
      }
    }
  }
  for (const x of signs) {
    for (const y of signs) {
      for (const z of signs) {
        facets.push({
          kind: "corner",
          normal: unit([x, y, z]),
          name: `${name(1, y)} ${name(2, z)} ${name(0, x)}`,
          points: [
            [x, y * C, z * C],
            [x * C, y, z * C],
            [x * C, y * C, z],
          ],
        });
      }
    }
  }
  return facets;
}

export const FACETS = build();

export interface Projection {
  visible(normal: Vec): boolean;
  /** A point or direction on screen (x right, y down), in cube units. */
  flat(p: Vec): [number, number];
}

/** What an orbit camera at `alpha`, `beta` sees. */
export function project(alpha: number, beta: number): Projection {
  const toCamera: Vec = [Math.cos(alpha) * Math.sin(beta), Math.cos(beta), Math.sin(alpha) * Math.sin(beta)];
  const forward: Vec = [-toCamera[0], -toCamera[1], -toCamera[2]];
  const right = unit(cross([0, 1, 0], forward));
  const up = cross(forward, right);
  return {
    visible: (normal) => dot(normal, toCamera) > 0.001,
    flat: (p) => [dot(p, right), -dot(p, up)],
  };
}

/** The camera angles that look straight at `normal`. */
export function angles(normal: Vec): { alpha: number; beta: number } {
  const level = Math.hypot(normal[0], normal[2]) < 1e-6;
  return {
    // Straight up or down: keep the front at the bottom of the screen.
    alpha: level ? -Math.PI / 2 : Math.atan2(normal[2], normal[0]),
    beta: Math.min(Math.PI - 0.01, Math.max(0.01, Math.acos(normal[1]))),
  };
}
