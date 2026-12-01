import { describe, expect, it } from "vitest";
import { dimensionality, emptyReadings, klipperSkew, nominalAt, type Readings, rows, rowCount, skew, spans, extrusion, suggestedFlow } from "./calistarMath";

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

describe("calistar extrusion", () => {
  /** A 3-point 120 mm star whose faces are each `d` mm over; X and Y filled. */
  const star = (d: number) => {
    const r = emptyReadings(3);
    for (let i = 0; i < 3; i++) {
      const nom = nominalAt(120, 3, i);
      r.xo[i] = r.yo[i] = [String(nom + 2 * d), "", ""];
      r.xi[i] = r.yi[i] = [String(nom - 2 * d), "", ""];
    }
    return r;
  };

  it("is zero for symmetric pairs, even with a size error", () => {
    const r = star(0);
    r.xo[0] = r.xi[0] = ["119.4", "", ""];
    const e = extrusion(r, 120, 3, 0.01)!;
    expect(e.delta).toBeCloseTo(0, 9);
    expect(e.verdict).toBe("noise");
    expect(e.pairs).toBe(6);
  });

  it("is positive when outer is larger than inner, negative the other way", () => {
    const over = extrusion(star(0.02), 120, 3, 0.01)!;
    expect(over.delta).toBeCloseTo(0.02, 9);
    expect(over.verdict).toBe("over");
    const under = extrusion(star(-0.02), 120, 3, 0.01)!;
    expect(under.delta).toBeCloseTo(-0.02, 9);
    expect(under.verdict).toBe("under");
  });

  it("propagates the caliper error and does not flag within noise", () => {
    const e = extrusion(star(0.001), 120, 3, 0.01)!;
    expect(e.sigma).toBeCloseTo(Math.sqrt((6 * 2 * 0.01 ** 2) / 16) / 6, 12);
    expect(e.verdict).toBe("noise");
    // Scatter between repeated readings widens the band.
    const r = star(0.02);
    for (const k of ["xo", "xi", "yo", "yi"] as const) r[k] = r[k].map((row) => [String(Number(row[0]) - 0.2), String(Number(row[0]) + 0.2), ""]);
    expect(extrusion(r, 120, 3, 0.01)!.verdict).toBe("noise");
  });

  it("needs both sides of a pair", () => {
    const r = emptyReadings(2);
    r.xo[0] = ["100.1", "", ""];
    r.yi[1] = ["49.9", "", ""];
    expect(extrusion(r, 100, 2, 0.01)).toBeNull();
  });

  it("moves the suggested flow against the error", () => {
    expect(suggestedFlow(0.98, 0.42, 0)).toBe(0.98);
    expect(suggestedFlow(0.98, 0.42, 0.02)).toBe(0.895);
    expect(suggestedFlow(0.98, 0.42, -0.02)!).toBeGreaterThan(0.98);
    expect(suggestedFlow(0.98, 0, 0.02)).toBeNull();
    expect(suggestedFlow(0.98, 0.42, -0.3)).toBeNull();
  });
});
