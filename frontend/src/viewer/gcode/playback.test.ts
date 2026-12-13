import { describe, expect, it } from "vitest";
import { clock, duration, readPath, sample, timeAt } from "./playback";
import { endOfLayer, readLayers } from "./meta";

// 10 mm at 10 mm/s, 20 mm at 20 mm/s, then up and back relatively.
const GCODE = ["G90", "G1 X0 Y0 Z0.2 F600", "G1 X10 E1", "G1 Y20 E1 F1200", "G91", "G1 Z0.2", "G1 X-10 E1"].join("\n") + "\n";

describe("playback", () => {
  const path = readPath(GCODE);

  it("times the moves by distance and feed", () => {
    expect(duration(path)).toBeCloseTo(0.02 + 1 + 1 + 0.01 + 0.5, 2);
  });

  it("moves the nozzle along the current move", () => {
    const half = sample(path, path.time[0] + 0.5);
    expect(half?.xyz[0]).toBeCloseTo(5);
    // Still on that move: the file is read up to the one before.
    expect(half?.position).toBe(GCODE.indexOf("G1 X10"));
    expect(sample(path, 1e9)?.position).toBe(GCODE.length);
    expect(sample(path, 1e9)?.xyz[0]).toBeCloseTo(0);
    expect(sample(readPath(""), 0)).toBeNull();
  });

  it("finds the time of a file position and the end of a layer", () => {
    expect(timeAt(path, GCODE.indexOf("G1 Y20"))).toBeCloseTo(path.time[1]);
    expect(timeAt(path, 0)).toBe(0);
    const layers = readLayers(GCODE);
    expect(endOfLayer(layers, 1, GCODE.length)).toBe(GCODE.indexOf("G1 X-10"));
    expect(endOfLayer(layers, 2, GCODE.length)).toBe(GCODE.length);
  });

  it("writes a clock", () => {
    expect(clock(75)).toBe("01:15");
    expect(clock(3725)).toBe("1:02:05");
  });
});
