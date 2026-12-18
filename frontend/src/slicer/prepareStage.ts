/**
 * The slicer's Prepare view: the printer's bed to scale, the parts laid out on it
 * (each turned by its rotation, standing on Z = 0), selection, and the "Lay on face"
 * tool (hover lights up a flat face of the selected part; click reports its normal).
 * Draws only when something changes. Colours come from Fieldwork tokens.
 */
import {
  BufferAttribute,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  EdgesGeometry,
  Group,
  HemisphereLight,
  LineBasicMaterial,
  LineSegments,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  PerspectiveCamera,
  PlaneGeometry,
  Raycaster,
  Scene,
  Vector2,
  Vector3,
  WebGLRenderer,
  GridHelper,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { flatFaces, type Bed, type Face, type Placed, type Rot } from "./slicerLogic";

export interface StagePart {
  /** Triangle soup in model coordinates. */
  tri: Float32Array;
  rot: Rot;
  /** `RRGGBB` or null. */
  colour: string | null;
  /** Per triangle, the filament it prints with (1-based, 0 = the part's `colour`). */
  fils?: Uint8Array;
  /** Filament → `RRGGBB`; filaments missing here take the part's `colour`. */
  palette?: Record<number, string>;
}

export interface PrepareStage {
  setBed(bed: Bed): void;
  setParts(parts: StagePart[], placed: Placed[], plate: number): void;
  select(part: number | null): void;
  /** Hover + click picks a flat face of the selected part. */
  setFaceTool(on: boolean): void;
  resetView(): void;
  dispose(): void;
}

export interface PrepareOptions {
  onSelect: (part: number) => void;
  /** A face of `part` was clicked with the face tool on: its model-space outward normal. */
  onFace: (part: number, normal: [number, number, number]) => void;
  /** The pointer is over `part`, on a triangle printed with filament `fil` (0 = none named); null = off the parts. */
  onHover?: (at: { part: number; fil: number; x: number; y: number } | null) => void;
}

function token(host: HTMLElement, name: string): Color {
  const probe = document.createElement("i");
  probe.style.color = `var(${name})`;
  host.appendChild(probe);
  const value = getComputedStyle(probe).color;
  probe.remove();
  return new Color().setStyle(value || "gray");
}

function rotMatrix(r: Rot): Matrix4 {
  return new Matrix4().set(r[0], r[1], r[2], 0, r[3], r[4], r[5], 0, r[6], r[7], r[8], 0, 0, 0, 0, 1);
}

/** Throws when the browser has no WebGL. */
export function createPrepareStage(host: HTMLElement, opts: PrepareOptions): PrepareStage {
  const renderer = new WebGLRenderer({ antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  host.appendChild(renderer.domElement);
  const scene = new Scene();
  const camera = new PerspectiveCamera(35, 1, 0.5, 20_000);
  camera.up.set(0, 0, 1);
  const light = new DirectionalLight(0xffffff, 1.5);
  light.position.set(-0.5, 0.8, 1);
  camera.add(light);
  scene.add(camera, new HemisphereLight(0xffffff, 0x555555, 1.3));
  const controls = new OrbitControls(camera, renderer.domElement);
  // Never under the bed: from below, the parts hide behind it and it looks empty.
  controls.maxPolarAngle = Math.PI / 2 - 0.05;
  const render =() => renderer.render(scene, camera);
  controls.addEventListener("change", render);

  const muted = token(host, "--fw-muted");
  const border = token(host, "--fw-border");
  const surface = token(host, "--fw-raised");
  const accent = token(host, "--fw-accent");

  const bedGroup = new Group();
  const partsGroup = new Group();
  const hoverGroup = new Group();
  scene.add(bedGroup, partsGroup, hoverGroup);

  let bed: Bed = { width: 256, depth: 256, height: null };
  let parts: StagePart[] = [];
  let faces: Face[][] = [];
  let selected: number | null = null;
  let faceTool = false;
  /** Each drawn mesh → its part. */
  let meshes: { mesh: Mesh; part: number }[] = [];

  const drawBed = () => {
    bedGroup.clear();
    const plate = new Mesh(
      new PlaneGeometry(bed.width, bed.depth),
      new MeshBasicMaterial({ color: surface, side: DoubleSide, transparent: true, opacity: 0.9 }),
    );
    plate.position.set(bed.width / 2, bed.depth / 2, -0.05);
    const edge = new LineSegments(new EdgesGeometry(new PlaneGeometry(bed.width, bed.depth)), new LineBasicMaterial({ color: muted }));
    edge.position.copy(plate.position);
    const size = Math.max(bed.width, bed.depth);
    const grid = new GridHelper(size, Math.max(2, Math.round(size / 20)), border, border);
    grid.rotation.x = Math.PI / 2;
    grid.position.set(bed.width / 2, bed.depth / 2, 0);
    grid.scale.set(bed.width / size, 1, bed.depth / size);
    bedGroup.add(plate, grid, edge);
  };

  const drawParts = (placed: Placed[], plate: number) => {
    partsGroup.clear();
    hoverGroup.clear();
    meshes = [];
    const geoms = parts.map((p) => {
      const g = new BufferGeometry();
      g.setAttribute("position", new BufferAttribute(p.tri, 3));
      g.computeVertexNormals();
      const own = p.colour ? new Color(`#${p.colour.replace(/^#/, "")}`) : muted.clone();
      const used = p.fils ? new Set(p.fils) : new Set<number>();
      // Several filaments: each triangle in its filament's colour.
      if (p.fils && p.palette && used.size > 1) {
        const byFil = new Map<number, Color>();
        const rgb = new Float32Array(p.fils.length * 9);
        p.fils.forEach((f, t) => {
          let c = byFil.get(f);
          if (!c) {
            const hex = p.palette?.[f];
            c = hex ? new Color(`#${hex.replace(/^#/, "")}`) : own;
            byFil.set(f, c);
          }
          for (let v = 0; v < 3; v++) rgb.set([c.r, c.g, c.b], t * 9 + v * 3);
        });
        g.setAttribute("color", new BufferAttribute(rgb, 3));
      }
      return { g, own: used.size === 1 && p.palette?.[[...used][0]] ? new Color(`#${p.palette[[...used][0]].replace(/^#/, "")}`) : own };
    });
    // With one part there's nothing to tell apart: no tint over its filament colour.
    const tint = parts.length > 1;
    for (const at of placed.filter((p) => p.plate === plate)) {
      const p = parts[at.part];
      if (!p) continue;
      const { g, own } = geoms[at.part];
      const painted = !!g.getAttribute("color");
      const mat = new MeshStandardMaterial({
        vertexColors: painted,
        color: painted ? new Color(0xffffff) : own,
        flatShading: true,
        side: DoubleSide,
        emissive: tint && at.part === selected ? accent : new Color(0),
        emissiveIntensity: tint && at.part === selected ? 0.25 : 0,
      });
      const mesh = new Mesh(g, mat);
      const m = rotMatrix(p.rot);
      // Stand it on the bed, centred on its placement.
      mesh.applyMatrix4(m);
      mesh.updateMatrixWorld();
      g.computeBoundingBox();
      const box = g.boundingBox;
      if (box) {
        const corners = [0, 1, 2, 3, 4, 5, 6, 7].map((i) =>
          new Vector3(i & 1 ? box.max.x : box.min.x, i & 2 ? box.max.y : box.min.y, i & 4 ? box.max.z : box.min.z).applyMatrix4(m),
        );
        const lo = corners.reduce((a, c) => a.min(c), corners[0].clone());
        const hi = corners.reduce((a, c) => a.max(c), corners[0].clone());
        mesh.position.set(at.x - (lo.x + hi.x) / 2, at.y - (lo.y + hi.y) / 2, -lo.z);
      }
      partsGroup.add(mesh);
      meshes.push({ mesh, part: at.part });
    }
  };

  const fit = () => {
    const r = Math.max(bed.width, bed.depth);
    controls.target.set(bed.width / 2, bed.depth / 2, 0);
    camera.position.set(bed.width / 2 - r * 0.15, -r * 0.95, r * 1.05);
    camera.updateProjectionMatrix();
    controls.update();
  };

  const resize = () => {
    const w = host.clientWidth || 1;
    const h = host.clientHeight || 1;
    renderer.setSize(w, h, false);
    renderer.domElement.style.width = "100%";
    renderer.domElement.style.height = "100%";
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    render();
  };
  const ro = new ResizeObserver(resize);
  ro.observe(host);

  // ── picking ──
  const ray = new Raycaster();
  const ndc = new Vector2();
  const hit = (e: PointerEvent) => {
    const r = renderer.domElement.getBoundingClientRect();
    ndc.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(ndc, camera);
    const hits = ray.intersectObjects(
      meshes.map((m) => m.mesh),
      false,
    );
    const h = hits[0];
    if (!h) return null;
    const part = meshes.find((m) => m.mesh === h.object)?.part ?? null;
    return part == null ? null : { part, mesh: h.object as Mesh, tri: h.faceIndex ?? -1 };
  };
  const faceAt = (part: number, tri: number) => {
    faces[part] ??= flatFaces(parts[part].tri);
    return faces[part].find((f) => f.tris.includes(tri)) ?? null;
  };
  let hovered = "";
  // What's under the pointer, at most once a frame (a big model is slow to ray-cast).
  let tipEvent: PointerEvent | null = null;
  let tipFrame = 0;
  let tipShown = false;
  const tipNow = () => {
    tipFrame = 0;
    const e = tipEvent;
    if (!e || !opts.onHover) return;
    const h = hit(e);
    if (!h && !tipShown) return;
    tipShown = !!h;
    opts.onHover(h ? { part: h.part, fil: parts[h.part]?.fils?.[h.tri] ?? 0, x: e.offsetX, y: e.offsetY } : null);
  };
  const onLeave = () => {
    tipEvent = null;
    if (tipShown) opts.onHover?.(null);
    tipShown = false;
  };
  const onMove = (e: PointerEvent) => {
    if (opts.onHover) {
      // Dragging turns the view: no tip meanwhile.
      if (e.buttons !== 0) onLeave();
      else {
        tipEvent = e;
        tipFrame ||= requestAnimationFrame(tipNow);
      }
    }
    if (!faceTool || selected == null) return;
    const h = hit(e);
    const f = h && h.part === selected ? faceAt(h.part, h.tri) : null;
    const key = f && h ? `${h.mesh.id}:${f.tris[0]}` : "";
    if (key === hovered) return;
    hovered = key;
    hoverGroup.clear();
    if (f && h) {
      const src = parts[h.part].tri;
      const out = new Float32Array(f.tris.length * 9);
      f.tris.forEach((t, i) => out.set(src.subarray(t * 9, t * 9 + 9), i * 9));
      const g = new BufferGeometry();
      g.setAttribute("position", new BufferAttribute(out, 3));
      const m = new Mesh(g, new MeshBasicMaterial({ color: accent, side: DoubleSide, polygonOffset: true, polygonOffsetFactor: -2 }));
      m.applyMatrix4(h.mesh.matrixWorld);
      hoverGroup.add(m);
    }
    render();
  };
  let down: { x: number; y: number } | null = null;
  const onDown = (e: PointerEvent) => (down = { x: e.clientX, y: e.clientY });
  const onUp = (e: PointerEvent) => {
    // A drag turns the view; only a click picks.
    if (!down || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return;
    down = null;
    const h = hit(e);
    if (!h) return;
    if (faceTool && h.part === selected) {
      const f = faceAt(h.part, h.tri);
      if (f) opts.onFace(h.part, f.normal);
      return;
    }
    opts.onSelect(h.part);
  };
  const el = renderer.domElement;
  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerleave", onLeave);
  el.addEventListener("pointerdown", onDown);
  el.addEventListener("pointerup", onUp);

  drawBed();
  fit();
  resize();

  let last: { placed: Placed[]; plate: number } = { placed: [], plate: 0 };
  return {
    setBed(b) {
      const changed = b.width !== bed.width || b.depth !== bed.depth;
      bed = b;
      drawBed();
      if (changed) fit();
      render();
    },
    setParts(ps, placed, plate) {
      if (ps.length !== parts.length || ps.some((p, i) => p.tri !== parts[i]?.tri)) faces = [];
      parts = ps;
      last = { placed, plate };
      drawParts(placed, plate);
      render();
    },
    select(part) {
      selected = part;
      drawParts(last.placed, last.plate);
      render();
    },
    setFaceTool(on) {
      faceTool = on;
      el.style.cursor = on ? "crosshair" : "";
      if (!on) {
        hoverGroup.clear();
        hovered = "";
        render();
      }
    },
    resetView() {
      fit();
      render();
    },
    dispose() {
      ro.disconnect();
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerleave", onLeave);
      if (tipFrame) cancelAnimationFrame(tipFrame);
      el.removeEventListener("pointerdown", onDown);
      el.removeEventListener("pointerup", onUp);
      controls.dispose();
      renderer.dispose();
      el.remove();
    },
  };
}
