import { describe, expect, it } from "vitest";
import type { SliceJobInfo } from "../api/types/SliceJobInfo";
import type { SuggestedBy } from "../api/types/SuggestedBy";
import {
  apply,
  arrange,
  bedOf,
  changeList,
  closeNeedsAsk,
  COMMON,
  effective,
  filamentPicks,
  fitProblem,
  flatFaces,
  groundOf,
  IDENTITY,
  largestFace,
  layOn,
  resetKeys,
  rowChanged,
  sceneTriangles,
  viewColour,
  matchFilaments,
  autoMatch,
  deltaE,
  filKey,
  groupFilaments,
  isTempMixError,
  pickQuality,
  missingFilaments,
  materialBase,
  plateChecks,
  type FilChoice,
  setValues,
  sizeAfter,
  sortPrinters,
  stageOf,
  stepValue,
  summary,
  tabChanges,
  turn,
  suggestionOf,
  autoMapOf,
  sendTarget,
  type SegRow,
  type StepRow,
} from "./slicerLogic";

const job = (state: SliceJobInfo["state"]): SliceJobInfo => ({
  id: "j1",
  state,
  printer_id: 1,
  name: "cube.gcode.3mf",
  swatch: false,
  progress: null,
  error: null,
  plates: [],
  refused: [],
  warnings: [],
  machine: "Bambu Lab A1 0.4 nozzle",
  process: "0.20mm Standard @BBL A1",
  filaments: [],
  nozzle: 0.4,
  guessed: [],
  saved_entry_id: null,
  saved_entry_ids: [],
  saved_format: null,
  created_at: "",
  finished_at: null,
});

const plateStats = (index: number) => ({ index, time_secs: 60, weight_g: 1, cost: 0, layer_count: 1, filaments: [] });

describe("send target", () => {
  it("is nothing until the slice is saved", () => {
    expect(sendTarget(job("done"), 1)).toBeNull();
  });
  it("is the one 3mf on the plate on screen", () => {
    const j = { ...job("saved"), plates: [plateStats(1), plateStats(2)], saved_entry_id: 7, saved_entry_ids: [7], saved_format: "3mf" };
    expect(sendTarget(j, 2)).toEqual({ fileId: 7, plate: 2 });
  });
  it("is that plate's own G-code file", () => {
    const j = { ...job("saved"), plates: [plateStats(1), plateStats(2), plateStats(3)], saved_entry_id: 4, saved_entry_ids: [4, 5, 6], saved_format: "gcode" };
    expect(sendTarget(j, 3)).toEqual({ fileId: 6, plate: 1 });
    expect(sendTarget(j, 1)).toEqual({ fileId: 4, plate: 1 });
  });
});

describe("stages", () => {
  it("follows the job", () => {
    expect(stageOf(null)).toBe("prepare");
    expect(stageOf(job("queued"))).toBe("slicing");
    expect(stageOf(job("slicing"))).toBe("slicing");
    expect(stageOf(job("done"))).toBe("result");
    expect(stageOf(job("saved"))).toBe("result");
    expect(stageOf(job("failed"))).toBe("prepare");
    expect(stageOf(job("cancelled"))).toBe("prepare");
  });
  it("asks before closing an unsaved result only", () => {
    expect(closeNeedsAsk(job("done"))).toBe(true);
    expect(closeNeedsAsk(job("saved"))).toBe(false);
    expect(closeNeedsAsk(null)).toBe(false);
  });
});

const base = {
  enable_support: "0",
  support_on_build_plate_only: "0",
  support_type: "normal(auto)",
  support_threshold_angle: "30",
  wall_loops: "2",
  sparse_infill_density: "15%",
  sparse_infill_pattern: "grid",
  top_shell_layers: "5",
  bottom_shell_layers: "3",
  brim_type: "auto_brim",
};
const seg = (id: string) => COMMON.find((r) => r.id === id) as SegRow;
const step = (id: string) => COMMON.find((r) => r.id === id) as StepRow;

describe("overrides", () => {
  it("only keeps values that differ from the preset", () => {
    let o = setValues(base, {}, { wall_loops: "3" });
    expect(o).toEqual({ wall_loops: "3" });
    o = setValues(base, o, { wall_loops: "2" });
    expect(o).toEqual({});
  });
  it("supports: touching build plate only sets both keys, reset clears both", () => {
    const sup = seg("supports");
    let o = setValues(base, {}, sup.write("plate"));
    expect(o).toEqual({ enable_support: "1", support_on_build_plate_only: "1" });
    const get = (k: string) => effective(base, o, k);
    expect(sup.read(get)).toBe("plate");
    expect(rowChanged(sup, o)).toBe(true);
    expect(tabChanges("support", o)).toBe(1);
    expect(seg("support_type").visible?.(get)).toBe(true);
    o = resetKeys(o, sup.keys);
    expect(o).toEqual({});
    expect(seg("support_type").visible?.((k: string) => effective(base, o, k))).toBe(false);
  });
  it("everywhere keeps the plate-only key at the preset", () => {
    const o = setValues(base, {}, seg("supports").write("everywhere"));
    expect(o).toEqual({ enable_support: "1" });
  });
  it("steps stay in range and keep Orca's form", () => {
    expect(stepValue(step("infill"), "15%", 1)).toBe("20%");
    expect(stepValue(step("infill"), "100%", 1)).toBe("100%");
    expect(stepValue(step("walls"), "1", -1)).toBe("1");
    expect(stepValue(step("overhang"), ["30"], 1)).toBe("35");
  });
  it("summarises the setup", () => {
    const o = setValues(base, {}, { ...seg("supports").write("plate"), support_type: "tree(auto)", wall_loops: "3", sparse_infill_pattern: "gyroid" });
    expect(summary((k) => effective(base, o, k))).toBe("Tree supports (plate only) · 3 walls · 15 % gyroid · 5/3 top/bottom · auto brim");
    expect(summary((k) => (base as Record<string, unknown>)[k])).toBe("No supports · 2 walls · 15 % grid · 5/3 top/bottom · auto brim");
  });
  it("lists the changes with the preset value", () => {
    expect(changeList(base, { wall_loops: "3" }, (k) => (k === "wall_loops" ? "Walls" : k))).toEqual(["Walls: 3 (preset 2)"]);
  });
});

describe("orientation", () => {
  it("lays a face down and tells the server its model normal", () => {
    const n: [number, number, number] = [0, -1, 0];
    const r = layOn(n);
    const down = apply(r, n);
    expect(down[2]).toBeCloseTo(-1);
    const g = groundOf(r);
    expect(g).toEqual({ by: "normal", normal: [0, -1, 0] });
    expect(groundOf(IDENTITY)).toBeNull();
  });
  it("quarter turns compose and come back", () => {
    let r = IDENTITY;
    for (let i = 0; i < 4; i++) r = turn(r, "x");
    expect(r.map((x) => Math.round(x))).toEqual(IDENTITY);
    // A Z turn keeps the same face down.
    expect(groundOf(turn(IDENTITY, "z"))).toBeNull();
  });
  it("a face pointing up turns over", () => {
    expect(apply(layOn([0, 0, 1]), [0, 0, 1])[2]).toBeCloseTo(-1);
  });
});

/** A 40 × 20 × 10 box as a triangle soup. */
function box(w: number, d: number, h: number): Float32Array {
  const v = [
    [0, 0, 0], [w, 0, 0], [w, d, 0], [0, d, 0],
    [0, 0, h], [w, 0, h], [w, d, h], [0, d, h],
  ];
  const quads = [
    [0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [3, 0, 4, 7],
  ];
  const out: number[] = [];
  for (const [a, b, c, e] of quads) out.push(...v[a], ...v[b], ...v[c], ...v[a], ...v[c], ...v[e]);
  return new Float32Array(out);
}

describe("faces and size", () => {
  const tri = box(40, 20, 10);
  it("groups the box into six flat faces", () => {
    const faces = flatFaces(tri);
    expect(faces).toHaveLength(6);
    const big = largestFace(faces);
    expect(big?.area).toBeCloseTo(800);
    expect(Math.abs(big?.normal[2] ?? 0)).toBeCloseTo(1);
  });
  it("measures after turning", () => {
    expect(sizeAfter(tri, IDENTITY).map(Math.round)).toEqual([40, 20, 10]);
    expect(sizeAfter(tri, turn(IDENTITY, "y")).map(Math.round)).toEqual([10, 20, 40]);
  });
});

describe("bed and fit", () => {
  const bed = bedOf({ printable_area: ["0x0", "256x0", "256x256", "0x256"], printable_height: "256" });
  it("reads Orca's bed", () => {
    expect(bed).toEqual({ width: 256, depth: 256, height: 256 });
    expect(bedOf({ printable_area: "0x0,120x0,120x120,0x120" })?.width).toBe(120);
  });
  it("says why a part doesn't fit", () => {
    expect(fitProblem([{ name: "a.stl", size: [100, 100, 10] }], bed)).toBeNull();
    expect(fitProblem([{ name: "big.stl", size: [300, 10, 10] }], bed)).toMatch(/big\.stl is 300 × 10 mm; the bed is 256 × 256 mm/);
    expect(fitProblem([{ name: "tall.stl", size: [10, 10, 300] }], bed)).toMatch(/300 mm tall/);
  });
  it("lays copies out in rows, centred, then on more plates", () => {
    const p = arrange([[60, 40]], [2], { width: 256, depth: 256, height: null });
    expect(p).toHaveLength(2);
    expect(p[0].y).toBeCloseTo(128);
    expect((p[0].x + p[1].x) / 2).toBeCloseTo(128);
    const many = arrange([[200, 200]], [2], { width: 256, depth: 256, height: null });
    expect(many.map((x) => x.plate)).toEqual([0, 1]);
  });
});

describe("printers and filament", () => {
  it("puts idle with matching filament first, unmapped last", () => {
    const s = sortPrinters([
      { id: 1, name: "P1S", state: "idle", mapped: false, match: true, left: null },
      { id: 2, name: "Busy", state: "printing", mapped: true, match: true, left: 600 },
      { id: 3, name: "A1", state: "idle", mapped: true, match: true, left: null },
      { id: 4, name: "V0", state: "idle", mapped: true, match: false, left: null },
      { id: 5, name: "Busier", state: "printing", mapped: true, match: true, left: 60 },
    ]);
    expect(s.map((p) => p.id)).toEqual([3, 4, 5, 2, 1]);
  });
  it("sends each filament once and points parts at it", () => {
    const r = filamentPicks([{ kind: "slot", slot: 1 }, { kind: "spool", spoolId: 32 }, { kind: "slot", slot: 1 }, { kind: "auto" }]);
    expect(r.index).toEqual([1, 2, 1, 3]);
    expect(r.filaments[1]).toEqual({ slot: null, spool_id: 32, filament_id: null, preset: null });
    expect(r.filaments[2]).toEqual({ slot: null, spool_id: null, filament_id: null, preset: null });
  });
});

describe("models", () => {
  it("flattens a scene with its part matrices", () => {
    const positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    const scene = {
      meshes: [{ positions, groups: [new Uint32Array([0, 1, 2])] }],
      parts: [{ mesh: 0, plate: 1, matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 10, 20, 0], colours: ["FF0000"] }],
    };
    const { tri, colour } = sceneTriangles(scene);
    expect([...tri]).toEqual([10, 20, 0, 11, 20, 0, 10, 21, 0]);
    expect(colour).toBe("FF0000");
  });
  it("shows one plate of a multi-plate project at a time", () => {
    const positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    const at = (x: number) => [1, 0, 0, 0, 1, 0, 0, 0, 1, x, 0, 0];
    const scene = {
      meshes: [{ positions, groups: [new Uint32Array([0, 1, 2])] }],
      parts: [
        { mesh: 0, plate: 1, matrix: at(0), colours: [null] },
        { mesh: 0, plate: 2, matrix: at(300), colours: [null] },
        { mesh: 0, plate: 2, matrix: at(310), colours: [null] },
      ],
    };
    expect(sceneTriangles(scene).tri.length).toBe(9);
    const two = sceneTriangles(scene, 2).tri;
    expect(two.length).toBe(18);
    expect(two[0]).toBe(300);
    // A plate that isn't there falls back to plate 1.
    expect(sceneTriangles(scene, 9).tri[0]).toBe(0);
  });
  it("knows each triangle's filament, painted groups included", () => {
    const positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    const scene = {
      meshes: [{ positions, groups: [new Uint32Array([0, 1, 2, 0, 2, 1]), new Uint32Array([1, 2, 0])] }],
      parts: [
        { mesh: 0, plate: 1, matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0], colours: [null, null], filaments: [1, 3] },
        { mesh: 0, plate: 1, matrix: [1, 0, 0, 0, 1, 0, 0, 0, 1, 9, 0, 0], colours: [null, null] },
      ],
    };
    expect([...sceneTriangles(scene).fils]).toEqual([1, 1, 3, 0, 0, 0]);
  });
  it("keeps very dark and very white filaments visible on the dark bed", () => {
    expect(viewColour("ff0000")).toBe("ff0000");
    expect(viewColour("#000000")).toBe("292929");
    expect(viewColour("ffffff")).toBe("e6e6e6");
    expect(viewColour("2b6cb0")).toBe("2b6cb0");
  });
});

describe("the quality a slice starts on", () => {
  const a1 = ["0.08mm Extra Fine @BBL A1", "0.12mm Fine @BBL A1", "0.16mm Optimal @BBL A1", "0.20mm Standard @BBL A1", "0.24mm Draft @BBL A1"];
  it("is 0.20mm Standard, not the thinnest", () => {
    expect(pickQuality(a1, null, null)).toBe("0.20mm Standard @BBL A1");
  });
  it("keeps the person's last pick, then the printer's set default", () => {
    expect(pickQuality(a1, "0.16mm Optimal @BBL A1", "0.24mm Draft @BBL A1")).toBe("0.24mm Draft @BBL A1");
    expect(pickQuality(a1, "0.16mm Optimal @BBL A1", "gone")).toBe("0.16mm Optimal @BBL A1");
  });
  it("takes a small nozzle's own Standard, else the layer nearest 0.20 mm", () => {
    expect(pickQuality(["0.06mm Fine @X 0.2 nozzle", "0.10mm Standard @X 0.2 nozzle", "0.14mm Draft @X 0.2 nozzle"], null, null)).toBe(
      "0.10mm Standard @X 0.2 nozzle",
    );
    expect(pickQuality(["0.08mm Fine @V", "0.18mm Mine @V", "0.28mm Fast @V"], null, null)).toBe("0.18mm Mine @V");
  });
});

describe("a 3MF project's filaments", () => {
  const loaded = [
    { tool: 0, material: "PLA", colour: "0A2CA0" },
    { tool: 1, material: "PLA", colour: "FFFFFF" },
    { tool: 2, material: "PLA", colour: "C12E1F" },
    { tool: 3, material: "PETG", colour: "000000" },
  ];
  it("puts each on the loaded slot of its material with the nearest colour", () => {
    const picks = matchFilaments(
      [
        { material: "PLA", colour: "#AFB1AE" },
        { material: "PETG", colour: "#FFFFFF" },
        { material: "PLA", colour: "#BB3D43" },
        { material: "pla", colour: null },
      ],
      loaded,
    );
    expect(picks).toEqual([
      { kind: "slot", slot: 1 },
      { kind: "slot", slot: 3 },
      { kind: "slot", slot: 2 },
      { kind: "slot", slot: 0 },
    ]);
  });
  it("santa: red goes to red, beige shares white, a far colour is flagged; one pick per colour", () => {
    const santa = [
      { material: "PLA", colour: "#FFFFFF" },
      { material: "PLA", colour: "#000000" },
      { material: "PLA", colour: "#F5D7B0" },
      { material: "PLA", colour: "#C8312A" },
    ];
    const ams = [
      { tool: 0, material: "PLA", colour: "0A2CA0" },
      { tool: 1, material: "PLA", colour: "FFFFFF" },
      { tool: 2, material: "PLA", colour: "C12E1F" },
      { tool: 3, material: "PLA", colour: "000000" },
      { tool: 254, material: "PLA", colour: "A0A0A0" },
    ];
    const auto = autoMatch(santa, ams);
    expect(auto.map((a) => a.choice)).toEqual([
      { kind: "slot", slot: 1 },
      { kind: "slot", slot: 3 },
      { kind: "slot", slot: 1 },
      { kind: "slot", slot: 2 },
    ]);
    expect(auto.every((a) => !a.far)).toBe(true);
    // Green with no green loaded: mapped, but flagged.
    expect(autoMatch([{ material: "PLA", colour: "#1E8C3A" }], ams)[0].far).toBe(true);
    // Three copies of the file: four shared rows, each used by all three.
    const groups = groupFilaments([santa, santa, null, santa]);
    expect(groups.map((g) => g.uses.length)).toEqual([3, 3, 3, 3]);
    expect(groups[0].uses.map((u) => u.part)).toEqual([0, 1, 3]);
    expect(filKey({ material: "pla+", colour: "ffffff" })).toBe(filKey({ material: "PLA", colour: "#FFFFFF" }));
    expect(deltaE("FFFFFF", "#ffffff")).toBe(0);
  });
  it("falls back to the nearest colour when the material isn't loaded, and calls it missing", () => {
    const wants = [
      { material: "PLA", colour: "#FFFFFF" },
      { material: "ABS", colour: "#C02020" },
    ];
    const picks = matchFilaments(wants, loaded);
    expect(picks).toEqual([
      { kind: "slot", slot: 1 },
      { kind: "slot", slot: 2 },
    ]);
    expect(missingFilaments(wants, picks, loaded, [false, false])).toEqual([1]);
    // Accepted (remapped by hand) or a spool picked from stock: not missing.
    expect(missingFilaments(wants, picks, loaded, [false, true])).toEqual([]);
    expect(missingFilaments(wants, [picks[0], { kind: "spool", spoolId: 9 }], loaded, [false, false])).toEqual([]);
    expect(matchFilaments(wants, [])).toEqual([{ kind: "auto" }, { kind: "auto" }]);
    // A printer that reports no materials can't be checked: nothing is "missing".
    expect(missingFilaments(wants, [{ kind: "auto" }, { kind: "auto" }], [], [false, false])).toEqual([]);
  });
  it("checks each plate's filaments as they will print", () => {
    const wants = [
      { material: "PLA", colour: "#AFB1AE" },
      { material: "PETG", colour: "#FFFFFF" },
    ];
    const withPetg = [...loaded];
    const picks: FilChoice[] = [
      { kind: "slot", slot: 1 },
      { kind: "slot", slot: 3 },
    ];
    const c = plateChecks({ 1: [1], 3: [1, 2] }, wants, picks, withPetg, []);
    expect(c[1]).toEqual({ materials: ["PLA"], missing: [], mixed: false });
    expect(c[3]).toEqual({ materials: ["PETG", "PLA"], missing: [], mixed: true });
    // PETG not loaded (missing): the plate says so instead.
    const c2 = plateChecks({ 3: [1, 2] }, wants, [picks[0], { kind: "slot", slot: 0 }], withPetg, [1]);
    expect(c2[3].missing).toEqual([2]);
  });
  it("matches material families, not exact names", () => {
    expect(materialBase("PLA+")).toBe("PLA");
    expect(materialBase("PETG-CF")).toBe("PETG");
    expect(materialBase(" pla silk")).toBe("PLA");
    expect(materialBase("")).toBeNull();
  });
  it("knows Orca's temperature-mix refusal", () => {
    expect(isTempMixError("OrcaSlicer could not slice: The temperature difference … (code -62)")).toBe(true);
    expect(isTempMixError("code -2")).toBe(false);
  });
});

describe("setting a printer up", () => {
  const map = (machine: string, nozzle: number) => ({ machine_preset: machine, nozzle, default_process: null, allowed_processes: [], swatch_process: null });
  const view = (by: SuggestedBy, mapped = false) => ({
    printer_id: 1,
    installed: 0.4,
    current: 0.4,
    nozzles: [0.2, 0.4].map((n) => ({
      nozzle: n,
      installed: n === 0.4,
      mapping: mapped ? map(`M ${n} nozzle`, n) : null,
      suggestion: mapped ? null : map(`M ${n} nozzle`, n),
      suggested_by: mapped ? null : by,
      processes: [],
    })),
  });
  it("suggests the nozzle the printer slices with", () => {
    expect(suggestionOf(view("name"))).toEqual({ mapping: map("M 0.4 nozzle", 0.4), by: "name", nozzle: 0.4 });
    expect(suggestionOf(view("name", true))).toBeNull();
  });
  it("sets up only a Bambu printer it is sure of", () => {
    expect(autoMapOf("bambu", view("model"))?.machine_preset).toBe("M 0.4 nozzle");
    expect(autoMapOf("bambu", view("profile"))).not.toBeNull();
    expect(autoMapOf("moonraker", view("model"))).toBeNull();
    expect(autoMapOf("bambu", view("generic"))).toBeNull();
    expect(autoMapOf("bambu", view("model", true))).toBeNull();
  });
});
