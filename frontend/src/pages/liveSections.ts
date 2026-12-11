import type { PrinterFeatures } from "../api/types/PrinterFeatures";

/** Which parts of the printer Live tab appear, from the server's capabilities only. */
export interface LiveSections {
  /** "Watch only" banner + status panel (state, progress, AMS). */
  watch: boolean;
  console: boolean;
  /** The console sends G-code but the printer never replies (Bambu). */
  console_send_only: boolean;
  macros: boolean;
  /** Temperature targets, presets and Off buttons (read-outs always show). */
  setTemps: boolean;
  /** Toolhead panel: any of jog / babystep / motors off. */
  toolhead: boolean;
  jog: boolean;
  babystep: boolean;
  motorsOff: boolean;
  extruder: boolean;
  /** Pause / resume / cancel while printing. */
  printControl: boolean;
  webcam: boolean;
  /** Phone: the "Controls" sheet button. */
  controlsSheet: boolean;
}

export function liveSections(c: PrinterFeatures): LiveSections {
  const toolhead = c.jog || c.z_babystep || c.motors_off;
  return {
    watch: c.watch_only,
    console: c.console,
    console_send_only: c.console_send_only,
    macros: c.macros,
    setTemps: c.set_temps,
    toolhead,
    jog: c.jog,
    babystep: c.z_babystep,
    motorsOff: c.motors_off,
    extruder: c.extruder,
    printControl: c.print_control,
    webcam: c.webcam,
    controlsSheet: c.set_temps || toolhead || c.extruder,
  };
}

/** What the camera area says when there is no picture to show. */
export function noCameraText(p: { reach?: "lan" | "cloud"; firmware: string }): string {
  if (p.reach === "cloud") return "No camera over Bambu Cloud";
  if (p.firmware === "bambu") return "Bambu camera not supported yet";
  // A Marlin board over TCP has no camera at all.
  if (p.firmware === "marlin_tcp") return "No camera";
  return "No camera configured";
}
