import { describe, expect, it } from "vitest";
import { bedFrom, filamentColours, layerAt, readLayers } from "./meta";

const GCODE = [
  "; printable_area = 0x0,220x0,220x200,0x200",
  "; filament_colour = #FF0000;#00FF00",
  "G90",
  "G1 Z0.2",
  "G1 X1 Y1 E.5",
  "G1 E-0.8 F2100",
  "G1 Z0.6 ; hop",
  "G1 X5 Y5",
  "G1 Z0.4",
  "G1 X6 Y5 E0.3 ; second layer",
  "G91",
  "G1 Z0.2",
  "G90",
  "G1 X7 Y5 E1.0",
].join("\n");

describe("G-code facts", () => {
  it("finds the layers, not the Z hops", () => {
    expect(readLayers(GCODE).heights).toEqual([0.2, 0.4, 0.6]);
    expect(readLayers("G1 Z0.2\nG1 X1 E0\nG1 E2\n").heights).toEqual([]);
  });

  it("counts the layer the file position is in", () => {
    const layers = readLayers(GCODE);
    const at = (line: string) => GCODE.indexOf(line);
    expect(layerAt(layers, at("G1 Z0.2"))).toBe(0);
    expect(layerAt(layers, at("G1 X1 Y1"))).toBe(1);
    expect(layerAt(layers, at("G1 X5 Y5"))).toBe(1); // hopped, still the first
    expect(layerAt(layers, at("G1 X6 Y5"))).toBe(2);
    expect(layerAt(layers, GCODE.length)).toBe(3);
  });

  it("reads bed and filament colours", () => {
    expect(bedFrom(GCODE)).toEqual({ x: [0, 220], y: [0, 200] });
    expect(filamentColours(GCODE)).toEqual(["#FF0000", "#00FF00"]);
    expect(bedFrom("G1 X1")).toBeNull();
    expect(filamentColours('; extruder_colour = "";""\n; filament_colour = #123456')).toEqual(["#123456"]);
  });
});
