import { describe, expect, it } from "vitest";
import svg2 from "../../public/calistar/meas_pts_2.svg?raw";
import svg3 from "../../public/calistar/meas_pts_3.svg?raw";
import svg4 from "../../public/calistar/meas_pts_4.svg?raw";
import svg5 from "../../public/calistar/meas_pts_5.svg?raw";
import { AXIS, dimensionLine, dimensionLines } from "./calistarDims";
import { FACES, REF_WIDTH, VIEWBOX } from "./calistarGeometry";
import { allPoints, partnerOf, ptKey, ptLabel } from "./calistarPoints";
import { wallEdges } from "./svgWalls";

const SVG: Record<number, string> = { 2: svg2, 3: svg3, 4: svg4, 5: svg5 };
const SIZES = ["80x2", "100x2", "120x2", "120x3", "140x4", "150x3", "150x5", "180x4", "180x5"].map((s) => s.split("x").map(Number));
const EDGES = Object.fromEntries(Object.entries(SVG).map(([m, s]) => [m, wallEdges(s)]));

/** Distance from (x, y) to the nearest wall edge. */
function toWall(m: number, x: number, y: number): number {
  let best = Infinity;
  for (const [ax, ay, bx, by] of EDGES[m]) {
    const dx = bx - ax, dy = by - ay;
    const t = dx || dy ? Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy))) : 0;
    best = Math.min(best, Math.hypot(x - ax - t * dx, y - ay - t * dy));
  }
  return best;
}

describe("calistar dimension lines", () => {
  it("puts every face endpoint on a wall edge (0.5 px), for every bundled size", () => {
    for (const [width, m] of SIZES) {
      const pxPerUnit = REF_WIDTH / VIEWBOX[m][0];
      for (const p of allPoints(m)) {
        const f = FACES[m][ptKey(p)];
        expect(f, `${width}x${m} ${ptLabel(p)}`).toBeDefined();
        expect(toWall(m, f[0], f[1]) * pxPerUnit, `${width}x${m} ${ptLabel(p)} face a`).toBeLessThanOrEqual(0.5);
        expect(toWall(m, f[2], f[3]) * pxPerUnit, `${width}x${m} ${ptLabel(p)} face b`).toBeLessThanOrEqual(0.5);
        // The drawn jaw ticks start exactly on those faces.
        const d = dimensionLine(m, width, p, true)!;
        expect(d.ticks.map((t) => [t[0], t[1]])).toEqual([[f[0], f[1]], [f[2], f[3]]]);
      }
    }
  });

  it("spans more outside than inside, and shrinks point by point", () => {
    for (const [width, m] of SIZES) {
      const span = (k: string, u: readonly [number, number]) => {
        const f = FACES[m][k];
        return (f[0] - f[2]) * u[0] + (f[1] - f[3]) * u[1];
      };
      for (const p of allPoints(m)) {
        const s = span(ptKey(p), AXIS[p.kind]);
        expect(s, `${width}x${m} ${ptLabel(p)}`).toBeGreaterThan(0);
        if (p.i > 0) expect(s).toBeLessThan(span(`${p.kind}${p.i - 1}`, AXIS[p.kind]));
        const q = partnerOf(p);
        if (q && p.kind.endsWith("o")) expect(s, `${width}x${m} ${ptLabel(p)} outer > inner`).toBeGreaterThan(span(ptKey(q), AXIS[q.kind]));
      }
    }
  });

  it("draws the active location only, thick on the focused row", () => {
    const pts = [{ kind: "xo", i: 1 }, { kind: "xi", i: 1 }] as const;
    const d = dimensionLines(3, 120, [...pts], pts[0]);
    expect(d.map((x) => [x.side, x.focus, x.text])).toEqual([["inner", false, "80.0"], ["outer", true, "80.0"]]);
    // Horizontal lines, outer and inner apart.
    for (const x of d) expect(x.line[1]).toBeCloseTo(x.line[3]);
    expect(Math.abs(d[0].line[1] - d[1].line[1])).toBeGreaterThan(5);
    expect(dimensionLines(3, 120, [{ kind: "d1", i: 0 }], { kind: "d1", i: 0 })).toHaveLength(1);
  });
});
