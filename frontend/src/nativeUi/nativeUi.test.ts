// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => {}) }));
vi.mock("../api/client", () => ({ api: {} }));

// In-memory localStorage (this jsdom setup has none).
const mem = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
  clear: () => mem.clear(),
});

import type { PrinterWithStatus } from "../api/client";
import type { PrinterFeatures } from "../api/types/PrinterFeatures";
import { printerMenuItems } from "../fleet/cardParts";
import { nativeUiTarget } from "./NativeUiHost";
import { nativeUiParams } from "./NativeUiWindow";
import { clampRect, closePanel, focusPanel, openOrFocus, placeFor, savePlace, type Panel } from "./panels";

const NONE: PrinterFeatures = {
  watch_only: false, console: false, macros: false, jog: false, z_babystep: false, motors_off: false, extruder: false,
  set_temps: false, print_control: false, webcam: false, files: false, terminal: false, send: false, native_ui: false, speed_levels: false, fans: false, console_send_only: false,
};

function printer(id: number, firmware: string, caps: Partial<PrinterFeatures>, nativeUi: { kind: string; url: string; frameable?: boolean } | null) {
  return {
    id,
    name: `P${id}`,
    firmware,
    capabilities: { ...NONE, ...caps },
    native_ui: nativeUi && { frameable: true, ...nativeUi },
    control_unsupported: null,
  } as unknown as PrinterWithStatus;
}

const sim = printer(7, "moonraker", { native_ui: true, print_control: true }, { kind: "Mainsail", url: "http://10.0.0.11/" });
const fluidd = printer(9, "moonraker", { native_ui: true }, { kind: "Fluidd", url: "http://voron.local/" });
const bambu = printer(4, "bambu", { watch_only: true }, null);
// Klipper whose web UI did not answer: the server sends native_ui=false.
const noUi = printer(5, "moonraker", { print_control: true }, null);
// Inconsistent payload: a URL but no capability must not show a button.
const capOff = printer(6, "moonraker", {}, { kind: "Mainsail", url: "http://x/" });
const octo = printer(3, "octoprint", { native_ui: true }, { kind: "OctoPrint", url: "http://10.0.0.11:8082/", frameable: false });

const labels = (p: PrinterWithStatus) =>
  printerMenuItems(p, "idle", [], () => {}, () => {}, () => {}).map((i) => (typeof i.label === "string" ? i.label : "?"));

describe("native UI capability gating", () => {
  it("offers the web UI only where the capability says so", () => {
    expect(nativeUiTarget(sim)).toEqual({ printerId: 7, printerName: "P7", kind: "Mainsail", url: "http://10.0.0.11/", frameable: true });
    expect(nativeUiTarget(fluidd)?.kind).toBe("Fluidd");
    // OctoPrint refuses framing: the target says so (own window / browser tab).
    expect(nativeUiTarget(octo)).toEqual({ printerId: 3, printerName: "P3", kind: "OctoPrint", url: "http://10.0.0.11:8082/", frameable: false });
    expect(nativeUiTarget(bambu)).toBeNull();
    expect(nativeUiTarget(noUi)).toBeNull();
    expect(nativeUiTarget(capOff)).toBeNull();
  });

  it("card menu names the web UI and leaves it out elsewhere", () => {
    expect(labels(sim)).toContain("Open Mainsail");
    expect(labels(fluidd)).toContain("Open Fluidd");
    for (const p of [bambu, noUi, capOff]) {
      expect(labels(p).some((l) => l.startsWith("Open M") || l.startsWith("Open F") || /native/i.test(l))).toBe(false);
    }
  });

  it("the card menu item opens that printer's web UI", () => {
    const open = vi.fn();
    const item = printerMenuItems(sim, "idle", [], () => {}, () => {}, open).find((i) => i.label === "Open Mainsail");
    item?.onSelect?.();
    expect(open).toHaveBeenCalledWith({ printerId: 7, printerName: "P7", kind: "Mainsail", url: "http://10.0.0.11/", frameable: true });
  });
});

describe("one panel per printer (browser)", () => {
  const t7 = nativeUiTarget(sim)!;
  const t9 = nativeUiTarget(fluidd)!;
  const place = () => ({ x: 10, y: 10, w: 800, h: 600 });

  it("opening again focuses the open panel instead of adding one", () => {
    let ps: Panel[] = [];
    ps = openOrFocus(ps, t7, place);
    ps = openOrFocus(ps, t9, place);
    expect(ps.map((p) => p.printerId)).toEqual([7, 9]);
    const front = (xs: Panel[]) => xs.reduce((a, b) => (b.order > a.order ? b : a)).printerId;
    expect(front(ps)).toBe(9);
    const moved = { ...ps[0], x: 300 };
    ps = [moved, ps[1]];
    ps = openOrFocus(ps, t7, place);
    expect(ps.length).toBe(2);
    expect(front(ps)).toBe(7);
    // Kept where the user put it.
    expect(ps.find((p) => p.printerId === 7)?.x).toBe(300);
  });

  it("focus and close", () => {
    let ps = openOrFocus(openOrFocus([], t7, place), t9, place);
    ps = focusPanel(ps, 7);
    expect(ps.find((p) => p.printerId === 7)!.order).toBeGreaterThan(ps.find((p) => p.printerId === 9)!.order);
    ps = closePanel(ps, 7);
    expect(ps.map((p) => p.printerId)).toEqual([9]);
  });

  it("remembers size and place per printer", () => {
    localStorage.clear();
    const p = openOrFocus([], t7, place)[0];
    savePlace({ ...p, x: 50, y: 60, w: 900, h: 500, maximized: true });
    expect(placeFor(7, 0, 1920, 1080)).toEqual({ x: 50, y: 60, w: 900, h: 500, maximized: true });
    // Another printer: default, centred, not maximized.
    expect(placeFor(9, 0, 1920, 1080).maximized).toBe(false);
  });

  it("keeps the title bar reachable", () => {
    const r = clampRect({ x: -5000, y: -50, w: 100, h: 99999 }, 1280, 800);
    expect(r.y).toBe(0);
    expect(r.x + r.w).toBeGreaterThanOrEqual(80);
    expect(r.h).toBe(800);
    expect(r.w).toBeGreaterThanOrEqual(420);
  });
});

describe("popup window parameters", () => {
  beforeEach(() => localStorage.clear());

  it("read from its own URL", () => {
    expect(nativeUiParams("?window=native-ui&printer=7&name=Sim&kind=Mainsail&url=http%3A%2F%2F10.0.0.11%2F")).toEqual({
      printerId: 7,
      printerName: "Sim",
      kind: "Mainsail",
      url: "http://10.0.0.11/",
    });
  });

  it("not a native-UI window, or not a web address: the normal app", () => {
    expect(nativeUiParams("")).toBeNull();
    expect(nativeUiParams("?printer=7&url=http%3A%2F%2Fx")).toBeNull();
    expect(nativeUiParams("?window=native-ui&url=javascript%3Aalert(1)")).toBeNull();
    expect(nativeUiParams("?window=native-ui&url=file%3A%2F%2F%2Fetc")).toBeNull();
  });
});
