/** The Babylon.js stage behind the G-code view: `@sindarius/gcodeviewer`, themed from Fieldwork. */
import GCodeViewer from "@sindarius/gcodeviewer";
import { angles, type Vec } from "./cube";
import type { Bed } from "./meta";

/** The library's colour modes. */
export const COLOUR = { filament: 0, speed: 1, feature: 2 } as const;
export type ColourMode = keyof typeof COLOUR;

export interface Options {
  bed: Bed;
  filament: string[];
  colour: ColourMode;
  travels: boolean;
  phone: boolean;
  onProgress: (fraction: number) => void;
  /** The camera turned. */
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
  setColour(mode: ColourMode): Promise<void>;
  /** Show the print as far as `at` has got; null shows the whole file. */
  follow(at: Follow | null): void;
  resetView(): void;
  /** Turn the camera to look from `normal`. */
  look(normal: Vec): void;
  dispose(): void;
}

/** A Fieldwork token as the `#rrggbb` the library takes. */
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

const brightness = (c: string) => parseInt(c.slice(1, 3), 16) + parseInt(c.slice(3, 5), 16) + parseInt(c.slice(5, 7), 16);

/** Black filament would vanish on the dark stage: lift very dark colours a little. */
function visible(c: string): string {
  if (brightness(c) >= 150) return c;
  return "#" + [1, 3, 5].map((i) => Math.min(255, parseInt(c.slice(i, i + 2), 16) + 64).toString(16).padStart(2, "0")).join("");
}

/** Throws when the browser has no WebGL. */
export async function createGcodeStage(host: HTMLElement, text: string, options: Options): Promise<GcodeStage> {
  const canvas = document.createElement("canvas");
  host.appendChild(canvas);
  const viewer = new GCodeViewer(canvas);
  await viewer.init();
  // Foreman draws its own view cube (NavCube): drop the library's.
  viewer.scene.afterRender = undefined;
  viewer.engine.scenes.slice(1).forEach((s) => s.dispose());
  const camera = viewer.orbitCamera;
  camera.onViewMatrixChangedObservable.add(() => options.onView(camera.alpha, camera.beta));
  const processor = viewer.gcodeProcessor;

  // The stage is the theme's darker end in both modes, as a slicer's preview.
  const ends = [token(host, "--fw-surface"), token(host, "--fw-text")].sort((a, b) => brightness(a) - brightness(b));
  viewer.setBackgroundColor(ends[0]);
  viewer.bed.setBedColor(token(host, "--fw-muted"));
  viewer.setProgressColor(token(host, "--fw-accent"));
  viewer.bed.buildVolume.x = { min: options.bed.x[0], max: options.bed.x[1] };
  viewer.bed.buildVolume.y = { min: options.bed.y[0], max: options.bed.y[1] };
  viewer.bed.setDelta(false);

  const spare = ["--fw-accent", "--fw-info", "--fw-success", "--fw-warning", "--fw-danger"].map((n) => token(host, n));
  processor.resetTools();
  // At least five tools, so a `T4` in a file with fewer colours still has one.
  for (let i = 0; i < Math.max(options.filament.length, spare.length); i++) {
    processor.addTool(visible(options.filament[i] ?? spare[i % spare.length]), 0.4);
  }
  viewer.updateRenderQuality(options.phone ? 3 : 4);
  processor.setColorMode(COLOUR[options.colour]);
  processor.setAlpha(true); // what isn't printed yet stays as a ghost
  processor.loadingProgressCallback = options.onProgress;

  let disposed = false;
  const dispose = () => {
    if (disposed) return;
    disposed = true;
    processor.cancelLoad = true;
    processor.loadingProgressCallback = null;
    viewer.engine.stopRenderLoop();
    viewer.engine.dispose();
    canvas.remove();
  };

  let following: Follow | null = null;
  let travels = options.travels;
  let top: number | null = null;

  let drawn = 0;
  const draw = (jump: boolean) => {
    const at = following ? following.position : viewer.fileSize;
    processor.updateFilePosition(at);
    // The library only takes segments away again when told to redraw.
    if (jump || at < drawn) processor.forceRedraw();
    drawn = at;
    viewer.setCursorVisiblity(!!following?.xyz);
    if (following?.xyz) {
      const [x, y, z] = following.xyz;
      viewer.updateToolPosition([
        { axes: "X", position: x },
        { axes: "Y", position: y },
        { axes: "Z", position: z },
      ]);
    }
    viewer.forceRender();
  };
  const restore = () => {
    viewer.toggleTravels(travels);
    viewer.setZClipPlane(top ?? 1_000_000, -1_000_000);
    draw(true);
  };

  try {
    viewer.resetCamera();
    await viewer.processFile(text);
    restore();
  } catch (e) {
    dispose();
    throw e;
  }

  const resize = new ResizeObserver(() => !disposed && viewer.engine.resize());
  resize.observe(host);

  return {
    setTop(z) {
      top = z === null ? null : z + 0.001;
      viewer.setZClipPlane(top ?? 1_000_000, -1_000_000);
    },
    setTravels(on) {
      travels = on;
      viewer.toggleTravels(on);
    },
    async setColour(mode) {
      processor.setColorMode(COLOUR[mode]);
      await viewer.reload();
      if (!disposed) restore();
    },
    follow(at) {
      const jump = !at !== !following;
      following = at;
      draw(jump);
    },
    resetView() {
      viewer.resetCamera();
      viewer.forceRender();
    },
    look(normal) {
      const { alpha, beta } = angles(normal);
      camera.alpha = alpha;
      camera.beta = beta;
      viewer.forceRender();
    },
    dispose() {
      resize.disconnect();
      dispose();
    },
  };
}
