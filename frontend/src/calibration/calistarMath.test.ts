import { describe, expect, it } from "vitest";
import { dimensionality, emptyReadings, klipperSkew, nominalAt, type Readings, rows, rowCount, skew, spans } from "./calistarMath";

/** A star printed with X scaled sx, Y scaled sy and the XY angle alpha (deg). */
function printed(width: number, m: number, sx: number, sy: number, alphaDeg: number): Readings {
  const r = emptyReadings(m);
  const a = (sx * Math.SQRT2) / 2, b = (sy * Math.SQRT2) / 2, c = Math.cos((alphaDeg * Math.PI) / 180);
  const p = Math.sqrt(a * a + b * b + 2 * a * b * c), q = Math.sqrt(a * a + b * b - 2 * a * b * c);
  const f = (kind: keyof Readings, k: number) =>
    r[kind].forEach((row, i) => (row[0] = String(nominalAt(width, m, i) * k)));
  f("xo", sx); f("xi", sx); f("yo", sy); f("yi", sy); f("d1", p); f("d2", q);
  return r;
}

describe("calistar worksheet maths", () => {
  it("nominals and row counts follow setNominals", () => {
    expect([0, 1, 2].map((i) => nominalAt(120, 3, i))).toEqual([120, 80, 40]);
    expect(rowCount("xo", 3)).toBe(3);
    expect(rowCount("d1", 3)).toBe(2);
    expect(emptyReadings(5).d2).toHaveLength(4);
  });

  it("a perfect star has no error and no skew", () => {
    const r = printed(120, 3, 1, 1, 90);
    expect(dimensionality(rows(r, "xo", 120, 3), 0.01)?.err).toBeCloseTo(0, 12);
    const s = skew(r, 120, 3, 0.01);
    expect(s?.skew).toBeCloseTo(0, 9);
  });

  it("recovers shrinkage and skew angle", () => {
    const r = printed(150, 5, 0.995, 0.99, 90.3);
    const x = dimensionality([...rows(r, "xo", 150, 5), ...rows(r, "xi", 150, 5)], 0.01);
    expect(x?.err).toBeCloseTo(-0.005, 9);
    expect(x?.n).toBe(10);
    expect(skew(r, 150, 5, 0.01)?.skew).toBeCloseTo(0.3, 6);
  });

  it("sigma: spread in readings and the caliper error raise it", () => {
    const r = printed(120, 3, 1, 1, 90);
    expect(dimensionality(rows(r, "xo", 120, 3), 0)?.sigma).toBe(0);
    r.xo[0] = ["120.1", "119.9", "120"];
    const s = dimensionality(rows(r, "xo", 120, 3), 0)!.sigma;
    expect(s).toBeCloseTo(Math.sqrt(0.1 ** 2 / 120 ** 2) / 3, 12);
    expect(skew(r, 120, 3, 0.01)!.sigma).toBeGreaterThan(0);
  });

  it("incomplete input gives no skew, comma decimals work", () => {
    const r = emptyReadings(3);
    r.xo[0] = ["120,2", "", ""];
    expect(rows(r, "xo", 120, 3)[0].mean).toBeCloseTo(120.2);
    expect(skew(r, 120, 3, 0.01)).toBeNull();
    expect(spans(r, "x", 120, 3)).toEqual([{ nominal: 120, readings: [120.2] }]);
  });

  it("Klipper values give Klipper's factor tan(90° − alpha)", () => {
    for (const [alpha, old] of [[90.3, 0], [89.5, 0], [90.2, -0.1]]) {
      const k = klipperSkew(alpha, old);
      // klippy/extras/skew_correction.py calc_skew_factor
      const side = Math.sqrt(2 * k.ac ** 2 + 2 * k.bd ** 2 - 4 * k.ad ** 2) / 2;
      const factor = Math.tan(Math.PI / 2 - Math.acos((k.ac ** 2 - side ** 2 - k.ad ** 2) / (2 * side * k.ad)));
      const want = Math.tan(((old + 90 - alpha) * Math.PI) / 180);
      expect(factor).toBeCloseTo(want, 6);
      expect(k.correctionDeg).toBeCloseTo(old + 90 - alpha, 9);
    }
  });
});
