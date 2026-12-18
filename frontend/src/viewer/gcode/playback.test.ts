import { describe, expect, it } from "vitest";
import { clock, duration, sample, timeAt, type Path } from "./playback";
import { endOfLayer, layerAt, layersOf } from "./meta";

// Three moves: 1 s to (10,0,0.2), 1 s to (10,20,0.2), 0.5 s to (0,20,0.4); each
// read once the file is past byte 10, 20, 30.
const PATH: Path = {
  time: Float64Array.from([1, 2, 2.5]),
  end: Float64Array.from([10, 20, 30]),
  xyz: Float32Array.from([10, 0, 0.2, 10, 20, 0.2, 0, 20, 0.4]),
};

describe("playback", () => {
  it("knows how long it takes", () => {
    expect(duration(PATH)).toBe(2.5);
  });

  it("moves the nozzle along the current move", () => {
    const half = sample(PATH, 1.5);
    expect(half?.xyz[1]).toBeCloseTo(10);
    // Still on that move: the file is read up to the one before.
    expect(half?.position).toBe(10);
    expect(sample(PATH, 1e9)?.position).toBe(30);
    expect(sample(PATH, 1e9)?.xyz[0]).toBeCloseTo(0);
    expect(sample({ time: new Float64Array(), end: new Float64Array(), xyz: new Float32Array() }, 0)).toBeNull();
  });

  it("finds the time of a file position", () => {
    expect(timeAt(PATH, 20)).toBe(2);
    expect(timeAt(PATH, 0)).toBe(0);
  });

  it("writes a clock", () => {
    expect(clock(75)).toBe("01:15");
    expect(clock(3725)).toBe("1:02:05");
  });
});

describe("layers", () => {
  // From a toolpath header: printing starts at 0.2 (byte 50), goes to 0.4 (byte 90),
  // back to 0.2 for a second object (byte 120; f32 noise), and to 0.6 (byte 200).
  const layers = layersOf([50, 0.2, 90, 0.4, 120, 0.20000000298, 200, 0.6]);

  it("lists each height once, in order", () => {
    expect(layers.heights).toEqual([0.2, 0.4, 0.6]);
    expect(layers.marks.map((m) => m.at)).toEqual([50, 90, 120, 200]);
  });

  it("counts the layer the file position is in", () => {
    expect(layerAt(layers, 10)).toBe(0);
    expect(layerAt(layers, 60)).toBe(1);
    expect(layerAt(layers, 100)).toBe(2);
    expect(layerAt(layers, 130)).toBe(1);
    expect(layerAt(layers, 1000)).toBe(3);
  });

  it("finds where a layer is done", () => {
    expect(endOfLayer(layers, 1, 999)).toBe(90);
    expect(endOfLayer(layers, 3, 999)).toBe(999);
  });
});
