import { describe, expect, it } from "vitest";
import type { PrinterFeatures } from "../api/types/PrinterFeatures";
import { liveSections, noCameraText } from "./liveSections";

// The three sets printer_features() produces (crates/foreman-core/src/compat.rs).
const none: PrinterFeatures = {
  watch_only: false, console: false, macros: false, jog: false, z_babystep: false, motors_off: false,
  extruder: false, set_temps: false, print_control: false, webcam: false, files: false, terminal: false, send: false,
  native_ui: false, speed_levels: false, fans: false, console_send_only: false,
};
const klipper: PrinterFeatures = {
  watch_only: false, console: true, macros: true, jog: true, z_babystep: true, motors_off: true,
  extruder: true, set_temps: true, print_control: true, webcam: true, files: true, terminal: true, send: true,
  native_ui: true, speed_levels: false, fans: false, console_send_only: false,
};
const bambuLan: PrinterFeatures = { ...none, watch_only: true };
const cloudOnly: PrinterFeatures = { ...none, watch_only: true };

describe("liveSections renders from capabilities only", () => {
  it("Klipper: every control, no watch-only banner", () => {
    const s = liveSections(klipper);
    expect(s).toMatchObject({ watch: false, console: true, macros: true, setTemps: true, toolhead: true, jog: true, babystep: true, motorsOff: true, extruder: true, printControl: true, webcam: true, controlsSheet: true });
  });

  it.each([["Bambu LAN", bambuLan], ["cloud only", cloudOnly]])("%s: watch-only, no controls", (_, caps) => {
    const s = liveSections(caps);
    expect(s.watch).toBe(true);
    for (const k of ["console", "macros", "setTemps", "toolhead", "jog", "babystep", "motorsOff", "extruder", "printControl", "controlsSheet"] as const) {
      expect(s[k], k).toBe(false);
    }
  });

  it("a printer with only babystep still gets the Toolhead panel, without the jog pad", () => {
    const s = liveSections({ ...none, z_babystep: true });
    expect(s).toMatchObject({ toolhead: true, jog: false, babystep: true, controlsSheet: true });
  });

  it("says honestly why there is no picture", () => {
    expect(noCameraText({ reach: "cloud", firmware: "bambu" })).toBe("No camera over Bambu Cloud");
    expect(noCameraText({ reach: "lan", firmware: "bambu" })).toBe("Bambu camera not supported yet");
    expect(noCameraText({ reach: "lan", firmware: "moonraker" })).toBe("No camera configured");
    expect(noCameraText({ reach: "lan", firmware: "marlin_tcp" })).toBe("No camera");
  });
});
