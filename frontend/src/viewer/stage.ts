/** The three.js stage behind the 3D view. Draws only when something changes. */
import {
  Box3,
  BufferAttribute,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  GridHelper,
  Group,
  HemisphereLight,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  PerspectiveCamera,
  Scene as ThreeScene,
  Sphere,
  SRGBColorSpace,
  Vector3,
  WebGLRenderer,
} from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { angles, type Vec } from "./gcode/cube";
import { matrixArgs, type Scene } from "./scene";

export interface Stage {
  showPlate(plate: number): void;
  /** Draws another model in the same place, the camera untouched. */
  setModel(model: Scene, plate: number): void;
  resetView(): void;
  /** Turns to a navigation cube facet. */
  look(normal: Vec): void;
  dispose(): void;
}

export interface StageOptions {
  /** Start (and reset to) straight above, fitted to the model's outline. */
  top?: boolean;
  /** false leaves the mouse wheel to the page. */
  zoom?: boolean;
  /** The camera's angles, as the navigation cube reads them. */
  onView?: (alpha: number, beta: number) => void;
}

/** A Fieldwork token as the `rgb(…)` the page resolves it to. */
function token(host: HTMLElement, name: string): Color {
  const probe = document.createElement("i");
  probe.style.color = `var(${name})`;
  host.appendChild(probe);
  const value = getComputedStyle(probe).color;
  probe.remove();
  return new Color().setStyle(value);
}

/** Black filament would vanish on a dark stage: lift very dark colours a little. */
function visible(c: Color): Color {
  const hsl = { h: 0, s: 0, l: 0 };
  c.getHSL(hsl, SRGBColorSpace);
  return hsl.l < 0.27 ? c.setHSL(hsl.h, hsl.s, 0.27, SRGBColorSpace) : c;
}

/** Throws when the browser has no WebGL. */
export function createStage(host: HTMLElement, initial: Scene, options: StageOptions = {}): Stage {
  let model = initial;
  const renderer = new WebGLRenderer({ antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  host.appendChild(renderer.domElement);

  const scene = new ThreeScene();
  const camera = new PerspectiveCamera(35, 1, 0.1, 10_000);
  camera.up.set(0, 0, 1); // print files are Z-up
  const light = new DirectionalLight(0xffffff, 1.6);
  light.position.set(-0.5, 0.8, 1);
  camera.add(light);
  scene.add(camera, new HemisphereLight(0xffffff, 0x555555, 1.4));

  const render = () => renderer.render(scene, camera);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.enableZoom = options.zoom ?? true;
  // The cube's world is Y-up: its y is our z.
  const report = () => {
    if (!options.onView) return;
    const d = camera.position.clone().sub(controls.target).normalize();
    options.onView(Math.atan2(d.y, d.x), Math.acos(Math.min(1, Math.max(-1, d.z))));
  };
  controls.addEventListener("change", () => {
    render();
    report();
  });

  const plain = token(host, "--fw-muted");
  const line = token(host, "--fw-border");

  const build = () =>
    model.meshes.map((m) => {
      const position = new BufferAttribute(m.positions, 3);
      return m.groups.map((index) => {
        const g = new BufferGeometry();
        g.setAttribute("position", position);
        g.setIndex(new BufferAttribute(index, 1));
        return g;
      });
    });
  let geometries = build();
  const materials = new Map<string, MeshStandardMaterial>();
  const material = (colour: string | null) => {
    const key = colour ?? "";
    let m = materials.get(key);
    if (!m) {
      m = new MeshStandardMaterial({
        color: colour ? visible(new Color(colour)) : plain,
        flatShading: true,
        roughness: 0.75,
        metalness: 0,
        side: DoubleSide,
      });
      materials.set(key, m);
    }
    return m;
  };

  let shown: Group | null = null;
  let grid: GridHelper | null = null;
  const bounds = new Box3();

  /** Where the camera sits, from the target, to look along a cube normal. */
  const direction = (normal: Vec) => {
    const { alpha, beta } = angles(normal);
    return new Vector3(Math.cos(alpha) * Math.sin(beta), Math.sin(alpha) * Math.sin(beta), Math.cos(beta));
  };

  const place = (from: Vector3, distance: number) => {
    camera.position.copy(from).multiplyScalar(distance).add(controls.target);
    camera.near = distance / 100;
    camera.far = distance * 100;
    camera.updateProjectionMatrix();
    controls.update();
    render();
    report();
  };

  const resetView = () => {
    const ball = bounds.getBoundingSphere(new Sphere());
    const half = (camera.fov * Math.PI) / 360;
    controls.target.copy(ball.center);
    if (options.top) {
      const size = bounds.getSize(new Vector3());
      const flat = Math.max(size.y / 2, size.x / 2 / camera.aspect, 1) / Math.tan(half);
      place(direction([0, 1, 0]), flat * 1.12 + size.z / 2);
      return;
    }
    // A tall, narrow stage (phone) is limited by its width.
    const fit = Math.min(half, Math.atan(Math.tan(half) * camera.aspect));
    place(new Vector3(-0.45, -1, 0.75).normalize(), (Math.max(ball.radius, 1) / Math.sin(fit)) * 1.05);
  };

  const showPlate = (plate: number, reframe = true) => {
    if (shown) scene.remove(shown);
    if (grid) {
      scene.remove(grid);
      grid.dispose();
      grid = null;
    }
    shown = new Group();
    for (const part of model.parts) {
      if (part.plate !== plate) continue;
      const matrix = new Matrix4().set(...(matrixArgs(part.matrix) as Parameters<Matrix4["set"]>));
      geometries[part.mesh].forEach((geometry, i) => {
        const mesh = new Mesh(geometry, material(part.colours[i]));
        mesh.matrixAutoUpdate = false;
        mesh.matrix.copy(matrix);
        shown!.add(mesh);
      });
    }
    scene.add(shown);
    shown.updateMatrixWorld(true);
    bounds.setFromObject(shown);
    if (bounds.isEmpty()) bounds.set(new Vector3(-50, -50, 0), new Vector3(50, 50, 50));

    // A 10 mm grid under the models, for scale.
    const size = bounds.getSize(new Vector3());
    const cells = Math.ceil((Math.max(size.x, size.y) * 1.3) / 10);
    const step = cells > 60 ? 50 : 10;
    const n = Math.max(2, Math.ceil((cells * 10) / step));
    grid = new GridHelper(n * step, n, line, line);
    grid.rotation.x = Math.PI / 2;
    const centre = bounds.getCenter(new Vector3());
    grid.position.set(centre.x, centre.y, bounds.min.z - 0.05);
    scene.add(grid);
    if (reframe) resetView();
    else render();
  };

  const resize = () => {
    const { clientWidth: w, clientHeight: h } = host;
    if (!w || !h) return;
    renderer.setSize(w, h);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    render();
  };
  const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resize);
  observer?.observe(host);
  resize();

  return {
    showPlate: (plate) => showPlate(plate),
    setModel(next, plate) {
      geometries.flat().forEach((g) => g.dispose());
      materials.forEach((m) => m.dispose());
      materials.clear();
      model = next;
      geometries = build();
      showPlate(plate, false);
    },
    resetView,
    look(normal) {
      place(direction(normal), camera.position.distanceTo(controls.target));
    },
    dispose() {
      observer?.disconnect();
      controls.dispose();
      geometries.flat().forEach((g) => g.dispose());
      materials.forEach((m) => m.dispose());
      grid?.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      renderer.domElement.remove();
    },
  };
}
