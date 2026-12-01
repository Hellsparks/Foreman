import { describe, expect, it } from "vitest";
import { emptyReadings, rowCount, ROW_KINDS } from "./calistarMath";
import { allPoints, nextUnmeasured, partnerOf, posOf, ptInfo, ptLabel } from "./calistarPoints";

describe("calistar points", () => {
  it("has a diagram position for every distance of every bundled size", () => {
    for (const m of [2, 3, 4, 5]) {
      const pts = allPoints(m);
      expect(pts.length).toBe(ROW_KINDS.reduce((a, k) => a + rowCount(k.kind, m), 0));
      for (const p of pts) expect(posOf(m, p), `${m} ${ptLabel(p)}`).not.toBeNull();
    }
  });

  it("pairs outer with inner and leaves diagonals alone", () => {
    expect(partnerOf({ kind: "xo", i: 1 })).toEqual({ kind: "xi", i: 1 });
    expect(partnerOf({ kind: "yi", i: 0 })).toEqual({ kind: "yo", i: 0 });
    expect(partnerOf({ kind: "d1", i: 0 })).toBeNull();
  });

  it("flags a reading more than 3 % off the nominal", () => {
    const r = emptyReadings(3);
    expect(ptInfo(r, 120, 3, { kind: "xo", i: 0 }).state).toBe("empty");
    r.xo[0] = ["119.8", "", ""];
    expect(ptInfo(r, 120, 3, { kind: "xo", i: 0 }).state).toBe("done");
    r.xo[0] = ["115", "", ""];
    expect(ptInfo(r, 120, 3, { kind: "xo", i: 0 }).state).toBe("off");
  });

  it("walks to the next empty distance and wraps", () => {
    const r = emptyReadings(2);
    expect(nextUnmeasured(r, 100, 2, null)).toEqual({ kind: "xo", i: 0 });
    r.xi[0] = ["100", "", ""];
    expect(nextUnmeasured(r, 100, 2, { kind: "xo", i: 0 })).toEqual({ kind: "xo", i: 1 });
    expect(nextUnmeasured(r, 100, 2, { kind: "d2", i: 0 })).toEqual({ kind: "xo", i: 0 });
    for (const p of allPoints(2)) r[p.kind][p.i] = ["50", "", ""];
    expect(nextUnmeasured(r, 100, 2, null)).toBeNull();
  });
});
