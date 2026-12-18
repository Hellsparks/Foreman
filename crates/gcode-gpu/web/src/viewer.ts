/** A WebGL2 G-code viewer: one instanced draw per block of moves, everything else
 * (what is printed, the height cut, colours) is a uniform. */

import { KIND_TRAVEL, RECORD_BYTES, type Toolpath } from "./format";
import { add, lookAt, multiply, normalize, perspective, scale, sub, type Vec3 } from "./math";
import { FLAT_FRAGMENT, FLAT_VERTEX, TRAVEL_VERTEX, TUBE_FRAGMENT, TUBE_VERTEX } from "./shaders";

export type ColourMode = "feature" | "tool" | "speed";

export interface Bed {
  x: [number, number];
  y: [number, number];
}

export interface ViewerOptions {
  /** Any CSS colour. */
  background?: string;
  bedColour?: string;
  gridColour?: string;
  travelColour?: string;
  /** What not-yet-printed moves fade towards. */
  ghostColour?: string;
  /** By feature number (see the header's `features`). */
  featureColours?: string[];
  /** By tool; the file's own filament colours come first, these fill the rest. */
  toolColours?: string[];
  /** Bed to draw; without one, a grid around the print. */
  bed?: Bed;
  /** Largest gap between a drawn arc and the true arc, in mm. */
  tolerance?: number;
  /** Opacity of the not-yet-printed ghost (0 hides it). */
  ghostAlpha?: number;
  /** The camera turned: yaw around Z and pitch above the bed, in radians. */
  onView?: (yaw: number, pitch: number) => void;
}

/** Orca-like defaults. */
export const FEATURE_COLOURS = [
  "#b0b0b0", // unknown
  "#ff8a1f", // outer wall
  "#ffd36b", // inner wall
  "#3d6bff", // overhang wall
  "#a24bd1", // solid infill
  "#c0392b", // sparse infill
  "#ff4d4d", // top surface
  "#6b8e23", // bottom surface
  "#4fa3e0", // bridge
  "#f5f5f5", // gap fill
  "#20c0a0", // skirt / brim
  "#41b04a", // support
  "#2e7d32", // support interface
  "#ff9eb0", // ironing
  "#8d8d8d", // prime tower
  "#5ac8fa", // custom
];

const DEFAULT_TOOLS = ["#e07a2e", "#3d8bfd", "#3fb950", "#d29922", "#db61a2", "#8b949e", "#a371f7", "#f85149"];

/** Rings along an arc's bead at most; the shader uses fewer when the curve allows. */
const ARC_RINGS = 16;

interface Block {
  vao: WebGLVertexArrayObject;
  buffer: WebGLBuffer;
  count: number;
}

export interface Stats {
  lines: number;
  arcs: number;
  travels: number;
  /** Bytes uploaded to the GPU. */
  gpuBytes: number;
}

export class GcodeViewer {
  private gl: WebGL2RenderingContext;
  private tube: WebGLProgram;
  private travel: WebGLProgram;
  private flat: WebGLProgram;
  private lineMesh: { vbo: WebGLBuffer; ibo: WebGLBuffer; indices: number };
  private arcMesh: { vbo: WebGLBuffer; ibo: WebGLBuffer; indices: number };
  private travelMesh: WebGLBuffer;
  private blocks: { lines?: Block; arcs?: Block; travels?: Block } = {};
  private bed?: { vao: WebGLVertexArrayObject; buffer: WebGLBuffer; grid: number; outline: number };
  private uniforms = new Map<WebGLProgram, Map<string, WebGLUniformLocation | null>>();
  private toolpath?: Toolpath;
  private options: ViewerOptions;
  private colours: {
    background: Vec3;
    bed: Vec3;
    grid: Vec3;
    travel: Vec3;
    ghost: Vec3;
    features: Float32Array;
    tools: Float32Array;
  };

  private yaw = -Math.PI / 2 + 0.6;
  private pitch = 0.6;
  private distance = 300;
  private target: Vec3 = [0, 0, 0];
  private zRange: [number, number] = [-1e9, 1e9];
  private progress: number | null = null;
  private mode: ColourMode = "feature";
  private travels = false;
  private ghost = true;
  private frame = 0;
  private resize: ResizeObserver;
  private cleanup: (() => void)[] = [];

  constructor(
    private canvas: HTMLCanvasElement,
    options: ViewerOptions = {},
  ) {
    const gl = canvas.getContext("webgl2", { antialias: true, alpha: false, preserveDrawingBuffer: false });
    if (!gl) throw new Error("WebGL2 is not available");
    this.gl = gl;
    this.options = options;
    this.colours = this.readColours(options);
    this.tube = this.program(TUBE_VERTEX, TUBE_FRAGMENT);
    this.travel = this.program(TRAVEL_VERTEX, FLAT_FRAGMENT);
    this.flat = this.program(FLAT_VERTEX, FLAT_FRAGMENT);
    this.lineMesh = this.beadMesh(1);
    this.arcMesh = this.beadMesh(ARC_RINGS);
    this.travelMesh = this.buffer(new Float32Array([0, 0, 1, 0]));
    this.resize = new ResizeObserver(() => this.redraw());
    this.resize.observe(canvas);
    this.controls();
  }

  /** Shows a toolpath, replacing the one shown. */
  load(toolpath: Toolpath): void {
    const gl = this.gl;
    for (const b of Object.values(this.blocks)) {
      if (b) {
        gl.deleteBuffer(b.buffer);
        gl.deleteVertexArray(b.vao);
      }
    }
    this.toolpath = toolpath;
    this.blocks = {
      lines: this.block(toolpath.lines, this.lineMesh),
      arcs: this.block(toolpath.arcs, this.arcMesh),
      travels: this.block(toolpath.travels, null),
    };
    this.colours = this.readColours(this.options);
    this.buildBed();
    this.zRange = [-1e9, 1e9];
    this.progress = null;
    this.resetView();
  }

  stats(): Stats {
    const h = this.toolpath?.header;
    const n = (h?.lines ?? 0) + (h?.arcs ?? 0) + (h?.travels ?? 0);
    return { lines: h?.lines ?? 0, arcs: h?.arcs ?? 0, travels: h?.travels ?? 0, gpuBytes: n * RECORD_BYTES };
  }

  /** Draw only moves whose top is between `bottom` and `top` (null: no limit). */
  setLayerRange(bottom: number | null, top: number | null): void {
    this.zRange = [bottom === null ? -1e9 : bottom - 1e-4, top === null ? 1e9 : top + 1e-4];
    this.redraw();
  }

  /** Show the print as far as a printer has read the file; null shows it all. */
  setProgress(filePosition: number | null): void {
    this.progress = filePosition;
    this.redraw();
  }

  setColourMode(mode: ColourMode): void {
    this.mode = mode;
    this.redraw();
  }

  setTravels(visible: boolean): void {
    this.travels = visible;
    this.redraw();
  }

  /** Show what isn't printed yet as a faint ghost. */
  setGhost(visible: boolean): void {
    this.ghost = visible;
    this.redraw();
  }

  /** Frames the whole print from the front-left, a little above. */
  resetView(): void {
    const h = this.toolpath?.header;
    const min: Vec3 = h ? h.min : [0, 0, 0];
    const max: Vec3 = h ? h.max : [200, 200, 0];
    this.target = scale(add(min, max), 0.5);
    const size = Math.max(max[0] - min[0], max[1] - min[1], max[2] - min[2], 20);
    this.distance = size * 1.9;
    this.yaw = -Math.PI / 2 - 0.6;
    this.pitch = 0.55;
    this.viewChanged();
  }

  /** Looks at the print from the side `normal` points to ([0,0,1]: from above). */
  look(normal: Vec3): void {
    const n = normalize(normal);
    this.pitch = Math.asin(Math.max(-0.999, Math.min(0.999, n[2])));
    if (Math.hypot(n[0], n[1]) > 1e-6) this.yaw = Math.atan2(n[1], n[0]);
    else this.yaw = -Math.PI / 2;
    this.viewChanged();
  }

  get view(): { yaw: number; pitch: number } {
    return { yaw: this.yaw, pitch: this.pitch };
  }

  /** Draws `frames` frames back to back, turning a little each time, and returns
   * the average milliseconds per frame (waits for the GPU each time). */
  benchmark(frames = 60): number {
    const gl = this.gl;
    const pixel = new Uint8Array(4);
    const start = performance.now();
    for (let i = 0; i < frames; i++) {
      this.yaw += (Math.PI * 2) / frames;
      this.draw();
      gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    }
    return (performance.now() - start) / frames;
  }

  dispose(): void {
    cancelAnimationFrame(this.frame);
    this.resize.disconnect();
    this.cleanup.forEach((f) => f());
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  // ---- drawing ----

  private redraw(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.draw();
    });
  }

  private viewChanged(): void {
    this.options.onView?.(this.yaw, this.pitch);
    this.redraw();
  }

  private eye(): Vec3 {
    const c = Math.cos(this.pitch);
    return add(this.target, scale([c * Math.cos(this.yaw), c * Math.sin(this.yaw), Math.sin(this.pitch)], this.distance));
  }

  private draw(): void {
    const gl = this.gl;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(this.canvas.clientWidth * dpr));
    const h = Math.max(1, Math.round(this.canvas.clientHeight * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    gl.viewport(0, 0, w, h);
    const bg = this.colours.background;
    gl.clearColor(bg[0], bg[1], bg[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);

    const eye = this.eye();
    const up: Vec3 = Math.abs(Math.cos(this.pitch)) < 1e-3 ? [0, 1, 0] : [0, 0, 1];
    const near = Math.max(this.distance * 0.005, 0.05);
    const far = this.distance * 20 + 2000;
    const viewProj = multiply(perspective((40 * Math.PI) / 180, w / h, near, far), lookAt(eye, this.target, up));
    const light = normalize(add(normalize(sub(eye, this.target)), [0, 0, 0.6]));
    const progress = this.progress === null ? 0xffffffff : Math.max(0, Math.min(0xffffffff, Math.floor(this.progress)));

    // Bed.
    if (this.bed) {
      gl.useProgram(this.flat);
      gl.uniformMatrix4fv(this.u(this.flat, "uViewProj"), false, viewProj);
      gl.bindVertexArray(this.bed.vao);
      gl.uniform4f(this.u(this.flat, "uColour"), ...this.colours.grid, 1);
      gl.drawArrays(gl.LINES, 0, this.bed.grid);
      gl.uniform4f(this.u(this.flat, "uColour"), ...this.colours.bed, 1);
      gl.drawArrays(gl.LINES, this.bed.grid, this.bed.outline);
    }

    // Printed (or everything).
    const tube = this.tube;
    gl.useProgram(tube);
    gl.uniformMatrix4fv(this.u(tube, "uViewProj"), false, viewProj);
    gl.uniform2f(this.u(tube, "uZRange"), this.zRange[0], this.zRange[1]);
    gl.uniform1ui(this.u(tube, "uProgress"), progress);
    gl.uniform1f(this.u(tube, "uTolerance"), this.options.tolerance ?? 0.005);
    gl.uniform1i(this.u(tube, "uMode"), this.mode === "tool" ? 1 : this.mode === "speed" ? 2 : 0);
    gl.uniform3fv(this.u(tube, "uFeatureColours"), this.colours.features);
    gl.uniform3fv(this.u(tube, "uToolColours"), this.colours.tools);
    const feed = this.toolpath?.header.feed_range ?? [0, 100];
    gl.uniform2f(this.u(tube, "uFeedRange"), feed[0], feed[1]);
    gl.uniform3f(this.u(tube, "uLight"), ...light);
    gl.uniform3f(this.u(tube, "uGhost"), ...this.colours.ghost);
    gl.uniform1i(this.u(tube, "uPass"), 0);
    gl.uniform1f(this.u(tube, "uAlpha"), 1);
    this.drawTubes();

    if (this.travels && this.blocks.travels) {
      const t = this.travel;
      gl.useProgram(t);
      gl.uniformMatrix4fv(this.u(t, "uViewProj"), false, viewProj);
      gl.uniform2f(this.u(t, "uZRange"), this.zRange[0], this.zRange[1]);
      gl.uniform1ui(this.u(t, "uProgress"), progress);
      gl.uniform1i(this.u(t, "uPass"), 0);
      gl.uniform4f(this.u(t, "uColour"), ...this.colours.travel, 1);
      gl.bindVertexArray(this.blocks.travels.vao);
      gl.drawArraysInstanced(gl.LINES, 0, 2, this.blocks.travels.count);
    }

    // Not printed yet: a see-through ghost that doesn't hide what's behind it.
    const ghostAlpha = this.options.ghostAlpha ?? 0.12;
    if (this.progress !== null && this.ghost && ghostAlpha > 0) {
      gl.useProgram(tube);
      gl.uniform1i(this.u(tube, "uPass"), 1);
      gl.uniform1f(this.u(tube, "uAlpha"), ghostAlpha);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
      gl.depthMask(false);
      this.drawTubes();
      gl.depthMask(true);
      gl.disable(gl.BLEND);
    }
    gl.bindVertexArray(null);
  }

  private drawTubes(): void {
    const gl = this.gl;
    for (const [block, mesh, rings] of [
      [this.blocks.lines, this.lineMesh, 1],
      [this.blocks.arcs, this.arcMesh, ARC_RINGS],
    ] as const) {
      if (!block || block.count === 0) continue;
      gl.uniform1f(this.u(this.tube, "uRings"), rings);
      gl.bindVertexArray(block.vao);
      gl.drawElementsInstanced(gl.TRIANGLES, mesh.indices, gl.UNSIGNED_SHORT, 0, block.count);
    }
  }

  // ---- set-up ----

  /** The bead mesh for one instance: `rings` + 1 rings of 4 corners, sides and end caps. */
  private beadMesh(rings: number) {
    const vertices: number[] = [];
    for (let i = 0; i <= rings; i++) for (let k = 0; k < 4; k++) vertices.push(i, k);
    const indices: number[] = [];
    const at = (i: number, k: number) => i * 4 + (k % 4);
    for (let i = 0; i < rings; i++) {
      for (let k = 0; k < 4; k++) {
        indices.push(at(i, k), at(i + 1, k), at(i + 1, k + 1), at(i, k), at(i + 1, k + 1), at(i, k + 1));
      }
    }
    indices.push(at(0, 0), at(0, 1), at(0, 2), at(0, 0), at(0, 2), at(0, 3));
    indices.push(at(rings, 0), at(rings, 2), at(rings, 1), at(rings, 0), at(rings, 3), at(rings, 2));
    const gl = this.gl;
    const vbo = this.buffer(new Float32Array(vertices));
    const ibo = gl.createBuffer();
    if (!ibo) throw new Error("WebGL buffer");
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(indices), gl.STATIC_DRAW);
    return { vbo, ibo, indices: indices.length };
  }

  /** A block of records on the GPU, with the attributes pointing into it. */
  private block(records: Uint8Array, mesh: { vbo: WebGLBuffer; ibo: WebGLBuffer } | null): Block | undefined {
    const gl = this.gl;
    const count = records.byteLength / RECORD_BYTES;
    if (count === 0) return undefined;
    const vao = gl.createVertexArray();
    if (!vao) throw new Error("WebGL vertex array");
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, mesh ? mesh.vbo : this.travelMesh);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    if (mesh) gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, mesh.ibo);
    const buffer = this.buffer(records);
    const S = RECORD_BYTES;
    const float = (loc: number, size: number, offset: number) => {
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, S, offset);
      gl.vertexAttribDivisor(loc, 1);
    };
    const int = (loc: number, size: number, type: number, offset: number) => {
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribIPointer(loc, size, type, S, offset);
      gl.vertexAttribDivisor(loc, 1);
    };
    float(1, 3, 0);
    float(2, 3, 12);
    float(3, 1, 24);
    int(4, 1, gl.UNSIGNED_INT, 28);
    int(5, 2, gl.UNSIGNED_SHORT, 32);
    int(6, 1, gl.UNSIGNED_SHORT, 36);
    int(7, 2, gl.UNSIGNED_BYTE, 38);
    gl.bindVertexArray(null);
    return { vao, buffer, count };
  }

  private buildBed(): void {
    const gl = this.gl;
    if (this.bed) {
      gl.deleteBuffer(this.bed.buffer);
      gl.deleteVertexArray(this.bed.vao);
    }
    const h = this.toolpath?.header;
    let bed = this.options.bed;
    if (!bed) {
      const lo = h ? h.min : [0, 0, 0];
      const hi = h ? h.max : [200, 200, 0];
      const pad = 20;
      bed = {
        x: [Math.floor((lo[0] - pad) / 10) * 10, Math.ceil((hi[0] + pad) / 10) * 10],
        y: [Math.floor((lo[1] - pad) / 10) * 10, Math.ceil((hi[1] + pad) / 10) * 10],
      };
    }
    const [x0, x1] = bed.x;
    const [y0, y1] = bed.y;
    const z = -0.01;
    const grid: number[] = [];
    for (let x = Math.ceil(x0 / 10) * 10; x <= x1; x += 10) grid.push(x, y0, z, x, y1, z);
    for (let y = Math.ceil(y0 / 10) * 10; y <= y1; y += 10) grid.push(x0, y, z, x1, y, z);
    const outline = [x0, y0, z, x1, y0, z, x1, y0, z, x1, y1, z, x1, y1, z, x0, y1, z, x0, y1, z, x0, y0, z];
    const vao = gl.createVertexArray();
    if (!vao) throw new Error("WebGL vertex array");
    gl.bindVertexArray(vao);
    const buffer = this.buffer(new Float32Array([...grid, ...outline]));
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
    this.bed = { vao, buffer, grid: grid.length / 3, outline: outline.length / 3 };
  }

  private buffer(data: ArrayBufferView): WebGLBuffer {
    const gl = this.gl;
    const b = gl.createBuffer();
    if (!b) throw new Error("WebGL buffer");
    gl.bindBuffer(gl.ARRAY_BUFFER, b);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    return b;
  }

  private program(vertex: string, fragment: string): WebGLProgram {
    const gl = this.gl;
    const shader = (type: number, source: string) => {
      const s = gl.createShader(type);
      if (!s) throw new Error("WebGL shader");
      gl.shaderSource(s, source);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
      return s;
    };
    const p = gl.createProgram();
    if (!p) throw new Error("WebGL program");
    gl.attachShader(p, shader(gl.VERTEX_SHADER, vertex));
    gl.attachShader(p, shader(gl.FRAGMENT_SHADER, fragment));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link");
    return p;
  }

  private u(p: WebGLProgram, name: string): WebGLUniformLocation | null {
    let m = this.uniforms.get(p);
    if (!m) this.uniforms.set(p, (m = new Map()));
    if (!m.has(name)) m.set(name, this.gl.getUniformLocation(p, name));
    return m.get(name) ?? null;
  }

  private readColours(o: ViewerOptions) {
    const fileTools = this.toolpath?.header.tool_colours ?? [];
    const tools = Array.from({ length: 16 }, (_, i) => fileTools[i] ?? o.toolColours?.[i] ?? DEFAULT_TOOLS[i % DEFAULT_TOOLS.length]);
    const features = Array.from({ length: 16 }, (_, i) => o.featureColours?.[i] ?? FEATURE_COLOURS[i]);
    return {
      background: rgb(o.background ?? "#16181d"),
      bed: rgb(o.bedColour ?? "#6b7280"),
      grid: rgb(o.gridColour ?? "#2a2e36"),
      travel: rgb(o.travelColour ?? "#5ac8fa"),
      ghost: rgb(o.ghostColour ?? "#9aa0a6"),
      features: new Float32Array(features.flatMap((c) => rgb(c))),
      tools: new Float32Array(tools.flatMap((c) => rgb(c))),
    };
  }

  // ---- mouse, touch, wheel ----

  private controls(): void {
    const c = this.canvas;
    const pointers = new Map<number, { x: number; y: number }>();
    let pinch = 0;
    const down = (e: PointerEvent) => {
      c.setPointerCapture(e.pointerId);
      pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (pointers.size === 2) pinch = spread();
    };
    const spread = () => {
      const [a, b] = [...pointers.values()];
      return Math.hypot(a.x - b.x, a.y - b.y);
    };
    const move = (e: PointerEvent) => {
      const last = pointers.get(e.pointerId);
      if (!last) return;
      const dx = e.clientX - last.x;
      const dy = e.clientY - last.y;
      last.x = e.clientX;
      last.y = e.clientY;
      if (pointers.size === 2) {
        const s = spread();
        if (pinch > 0) this.distance *= pinch / Math.max(s, 1);
        pinch = s;
        this.pan(dx / 2, dy / 2);
      } else if (e.buttons & 6 || e.shiftKey) {
        this.pan(dx, dy);
      } else {
        this.yaw -= dx * 0.008;
        this.pitch = Math.max(-1.55, Math.min(1.55, this.pitch + dy * 0.008));
      }
      this.viewChanged();
    };
    const up = (e: PointerEvent) => {
      pointers.delete(e.pointerId);
      pinch = 0;
    };
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      this.distance = Math.max(1, Math.min(5000, this.distance * Math.exp(e.deltaY * 0.0012)));
      this.viewChanged();
    };
    const menu = (e: Event) => e.preventDefault();
    c.style.touchAction = "none";
    c.addEventListener("pointerdown", down);
    c.addEventListener("pointermove", move);
    c.addEventListener("pointerup", up);
    c.addEventListener("pointercancel", up);
    c.addEventListener("wheel", wheel, { passive: false });
    c.addEventListener("contextmenu", menu);
    this.cleanup.push(() => {
      c.removeEventListener("pointerdown", down);
      c.removeEventListener("pointermove", move);
      c.removeEventListener("pointerup", up);
      c.removeEventListener("pointercancel", up);
      c.removeEventListener("wheel", wheel);
      c.removeEventListener("contextmenu", menu);
    });
  }

  private pan(dx: number, dy: number): void {
    const eye = this.eye();
    const forward = normalize(sub(this.target, eye));
    const right = normalize([forward[1], -forward[0], 0]);
    const upv = normalize([
      right[1] * forward[2] - right[2] * forward[1],
      right[2] * forward[0] - right[0] * forward[2],
      right[0] * forward[1] - right[1] * forward[0],
    ]);
    const k = (this.distance * 0.75) / Math.max(this.canvas.clientHeight, 1);
    this.target = add(this.target, add(scale(right, -dx * k), scale(upv, dy * k)));
  }
}

/** Any CSS colour as 0–1 RGB. */
function rgb(colour: string): Vec3 {
  const ctx = document.createElement("canvas").getContext("2d");
  if (ctx) {
    ctx.fillStyle = "#000";
    ctx.fillStyle = colour;
    const v = ctx.fillStyle;
    if (v.startsWith("#") && v.length === 7) {
      return [1, 3, 5].map((i) => parseInt(v.slice(i, i + 2), 16) / 255) as Vec3;
    }
    const m = v.match(/[\d.]+/g);
    if (m && m.length >= 3) return [Number(m[0]) / 255, Number(m[1]) / 255, Number(m[2]) / 255];
  }
  return [0.5, 0.5, 0.5];
}

export { KIND_TRAVEL };
