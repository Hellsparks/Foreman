/**
 * The stage behind the G-code view: `gcode-gpu`'s WebGL2 viewer, themed from Fieldwork.
 * The server reads the file into a binary toolpath (one record per move, arcs kept
 * whole); everything here is uniforms on it, so no slider redraws the file.
 */
import { GcodeViewer, type ColourMode as GpuColour, type Toolpath } from "gcode-gpu";
import type { Vec } from "./cube";
import type { Bed } from "./meta";

/** Foreman's names for the colour modes. */
const COLOUR: Record<ColourMode, GpuColour> = { filament: "tool", speed: "speed", feature: "feature" };
export type ColourMode = "filament" | "speed" | "feature";

export interface Options {
  /** Used when the file names no bed of its own. */
  bed: Bed | null;
  colour: ColourMode;
  travels: boolean;
  /** The camera turned (Babylon's orbit angles, which the nav cube speaks). */
  onView: (alpha: number, beta: number) => void;
}

export interface Follow {
  position: number;
  xyz: [number, number, number] | null;
}

export interface GcodeStage {
  /** Draw up to height `z` only; null draws everything. */
  setTop(z: number | null): void;
  setTravels(visible: boolean): void;
  setColour(mode: ColourMode): void;
  /** Show the print as far as `at` has got; null shows the whole file. */
  follow(at: Follow | null): void;
  resetView(): void;
  /** Turn the camera to look from `normal` (the nav cube's world: Y up, front at -Z). */
  look(normal: Vec): void;
  dispose(): void;
}

/** A Fieldwork token as `#rrggbb`. */
function token(host: HTMLElement, name: string): string {
  const probe = document.createElement("i");
  probe.style.color = `var(${name})`;
  host.appendChild(probe);
  const value = getComputedStyle(probe).color;
  probe.remove();
  return hex(value);
}

function hex(rgb: string): string {
  const parts = rgb.match(/[\d.]+/g)?.slice(0, 3).map(Number) ?? [0, 0, 0];
  // `color(srgb r g b)` counts to 1, `rgb()` to 255.
  const scale = rgb.startsWith("color(") ? 255 : 1;
  return "#" + parts.map((p) => Math.round(p * scale).toString(16).padStart(2, "0")).join("");
}

const channels = (c: string) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16));
const brightness = (c: string) => channels(c).reduce((a, b) => a + b, 0);
const toHex = (v: number[]) => "#" + v.map((x) => Math.round(Math.min(255, Math.max(0, x))).toString(16).padStart(2, "0")).join("");

/** `a` moved `t` of the way to `b`. */
const mix = (a: string, b: string, t: number) => {
  const [x, y] = [channels(a), channels(b)];
  return toHex(x.map((v, i) => v + (y[i] - v) * t));
};

/** Black filament would vanish on the dark stage: lift very dark colours a little. */
function visible(c: string): string {
  if (!/^#[0-9a-f]{6}$/i.test(c) || brightness(c) >= 150) return c;
  return toHex(channels(c).map((v) => v + 64));
}

/** Throws when the browser has no WebGL2. */
export function createGcodeStage(host: HTMLElement, toolpath: Toolpath, options: Options): GcodeStage {
  const canvas = document.createElement("canvas");
  host.appendChild(canvas);
  // The stage is the theme's darker end in both modes, as a slicer's preview.
  const [dark, light] = [token(host, "--fw-surface"), token(host, "--fw-text")].sort((a, b) => brightness(a) - brightness(b));
  const muted = token(host, "--fw-muted");
  const spare = ["--fw-accent", "--fw-info", "--fw-success", "--fw-warning", "--fw-danger"].map((n) => token(host, n));
  let viewer: GcodeViewer;
  try {
    viewer = new GcodeViewer(canvas, {
      background: dark,
      bedColour: muted,
      gridColour: mix(dark, light, 0.12),
      ghostColour: mix(dark, light, 0.55),
      nozzleColour: token(host, "--fw-accent"),
      travelColour: token(host, "--fw-info"),
      toolColours: spare,
      toolColour: visible,
      bed: options.bed ?? undefined,
      // yaw is Babylon's alpha (both turn around the up axis from +X); pitch is
      // measured up from the bed, beta down from straight above.
      onView: (yaw, pitch) => options.onView(yaw, Math.PI / 2 - pitch),
    });
  } catch (e) {
    canvas.remove();
    throw e;
  }
  viewer.load(toolpath);
  viewer.setColourMode(COLOUR[options.colour]);
  viewer.setTravels(options.travels);

  return {
    setTop(z) {
      viewer.setLayerRange(null, z);
    },
    setTravels(on) {
      viewer.setTravels(on);
    },
    setColour(mode) {
      viewer.setColourMode(COLOUR[mode]);
    },
    follow(at) {
      viewer.setProgress(at ? at.position : null);
      viewer.setNozzle(at?.xyz ?? null);
    },
    resetView() {
      viewer.resetView();
    },
    look([x, y, z]) {
      // The cube's world has Y up and the printer's Y at Z.
      viewer.look([x, z, y]);
    },
    dispose() {
      viewer.dispose();
      canvas.remove();
    },
  };
}
