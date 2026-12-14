import { describe, expect, it } from "vitest";
import { isConfigName, tokenize } from "./klipperSyntax";

const kinds = (line: string) => tokenize(line).filter((t) => t.kind !== "plain").map((t) => `${t.kind}:${t.text}`);

describe("klipper highlighting", () => {
  it("keeps every character, so the painted layer lines up", () => {
    const lines = [
      "",
      "[gcode_macro PRINT_START]  # start",
      "step_pin: !PB13 ; x",
      "  {% set BED = params.BED|default(60)|float %}",
      "  G1 X-10.5 F3000 {# jinja #}",
      "#*# [probe]",
      '  RESPOND MSG="Heating; wait"',
      "\tcontrol = pid",
    ];
    for (const line of lines) expect(tokenize(line).map((t) => t.text).join("")).toBe(line);
  });

  it("marks sections, keys, pins, values and comments", () => {
    expect(kinds("[gcode_macro PRINT_START]")).toEqual(["section:[gcode_macro", "name: PRINT_START", "section:]"]);
    expect(kinds("step_pin: ^!PB13 # x")).toEqual(["key:step_pin", "pin:^!PB13", "comment:# x"]);
    expect(kinds("sensor_pin = sb2040:gpio27")).toEqual(["key:sensor_pin", "pin:sb2040:gpio27"]);
    expect(kinds("rotation_distance: 40.0")).toEqual(["key:rotation_distance", "value:40.0"]);
    expect(kinds("keep_raw_data: False")).toEqual(["key:keep_raw_data", "value:False"]);
    expect(kinds("#*# x = 1")).toEqual(["autosave:#*# x = 1"]);
  });

  it("marks G-code, macro calls and jinja in gcode blocks", () => {
    expect(kinds("  G28 X")).toEqual(["command:G28"]);
    expect(kinds("    BED_MESH_CALIBRATE")).toEqual(["command:BED_MESH_CALIBRATE"]);
    expect(kinds("  M140 S{BED}")).toEqual(["command:M140", "jinja:{BED}"]);
    expect(kinds("  {% if x %}")).toEqual(["jinja:{% if x %}"]);
  });

  it("highlights config files only", () => {
    expect(isConfigName("printer.cfg")).toBe(true);
    expect(isConfigName("moonraker.conf")).toBe(true);
    expect(isConfigName("klippy.log")).toBe(false);
  });
});
