import { describe, expect, it } from "vitest";
import svg2 from "../../public/calistar/meas_pts_2.svg?raw";
import svg3 from "../../public/calistar/meas_pts_3.svg?raw";
import svg4 from "../../public/calistar/meas_pts_4.svg?raw";
import svg5 from "../../public/calistar/meas_pts_5.svg?raw";
import { CHIP_PX, REF_WIDTH, VIEWBOX } from "./calistarGeometry";
import { allPoints, posOf, ptLabel } from "./calistarPoints";
import { wallsOnly } from "./calistarSvg";

const SVG: Record<number, string> = { 2: svg2, 3: svg3, 4: svg4, 5: svg5 };
/** The bundled catalogue (crates/foreman-core/src/calistar.rs). */
const SIZES = ["80x2", "100x2", "120x2", "120x3", "140x4", "150x3", "150x5", "180x4", "180x5"];

describe("calistar diagrams", () => {
  it("shows wall geometry only: no printed text, no label arrows", () => {
    for (const [m, svg] of Object.entries(SVG)) {
      expect(svg, m).toMatch(/<text\b/);
      const out = wallsOnly(svg);
      expect(out, m).not.toMatch(/<text\b|<tspan\b|marker-start\s*:\s*url/);
      // Exactly one drawn path outside <defs>: the star's walls.
      const body = out.slice(out.indexOf("</defs>"));
      expect(body.match(/<path\b/g)?.length, m).toBe(1);
      expect(out, m).toContain(`viewBox="0 0 ${VIEWBOX[Number(m)][0]} ${VIEWBOX[Number(m)][1]}"`);
    }
  });

  it("never overlaps two chips, at any bundled size", () => {
    for (const size of SIZES) {
      const m = Number(size.split("x")[1]);
      const [vw, vh] = VIEWBOX[m];
      const height = (REF_WIDTH * vh) / vw;
      const boxes = allPoints(m).map((p) => {
        const at = posOf(m, p);
        expect(at, `${size} ${ptLabel(p)}`).not.toBeNull();
        const x = (at!.x / 100) * REF_WIDTH;
        const y = (at!.y / 100) * height;
        return { name: ptLabel(p), x0: x - CHIP_PX.w / 2, x1: x + CHIP_PX.w / 2, y0: y - CHIP_PX.h / 2, y1: y + CHIP_PX.h / 2 };
      });
      boxes.forEach((a, i) => {
        expect(a.x0 >= 0 && a.y0 >= 0 && a.x1 <= REF_WIDTH && a.y1 <= height, `${size} ${a.name} inside`).toBe(true);
        for (const b of boxes.slice(i + 1)) {
          const apart = a.x1 <= b.x0 || b.x1 <= a.x0 || a.y1 <= b.y0 || b.y1 <= a.y0;
          expect(apart, `${size}: ${a.name} overlaps ${b.name}`).toBe(true);
        }
      });
    }
  });
});
