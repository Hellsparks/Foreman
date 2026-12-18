/** The dead simple test app: send a G-code file to the demo server, draw what comes back. */
import { decode, GcodeViewer, type ColourMode, type Toolpath } from "../web/src/index";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const canvas = $<HTMLCanvasElement>("view");
const stats = $<HTMLDivElement>("stats");
const top = $<HTMLInputElement>("top");
const progress = $<HTMLInputElement>("progress");
const viewer = new GcodeViewer(canvas);
let toolpath: Toolpath | null = null;

/** Timings of the last load, for people and for the headless check. */
const result: Record<string, number | string> = {};
(window as unknown as { demo: unknown }).demo = { result, viewer, load };

let current: { file: Blob; name: string } | null = null;

async function load(file: Blob, name: string, plate?: string) {
  current = { file, name };
  stats.textContent = `Loading ${name} …`;
  for (const k of Object.keys(result)) delete result[k];
  const t0 = performance.now();
  // Plain G-code shrinks 5–6× gzipped, which matters over Wi-Fi; a 3MF is zipped already.
  let body: BodyInit = file;
  const headers: Record<string, string> = {};
  if (!name.toLowerCase().endsWith(".3mf") && typeof CompressionStream !== "undefined") {
    body = await new Response(file.stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer();
    headers["Content-Encoding"] = "gzip";
  }
  const sentMB = (body instanceof ArrayBuffer ? body.byteLength : file.size) / 1e6;
  const tSend = performance.now();
  const response = await fetch(plate ? `/parse?plate=${plate}` : "/parse", { method: "POST", body, headers });
  if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
  const buffer = await response.arrayBuffer();
  const t1 = performance.now();
  // A .gcode.3mf: the plates in it, the one shown first.
  const plates = (response.headers.get("X-Plates") ?? "").split(",").filter(Boolean);
  const plateSelect = $<HTMLSelectElement>("plate");
  plateSelect.replaceChildren(...[...plates].sort((a, b) => +a - +b).map((p) => new Option(`Plate ${p}`, p)));
  plateSelect.value = plates[0] ?? "";
  $("plateRow").hidden = plates.length < 2;
  const timing = response.headers.get("Server-Timing") ?? "";
  const serverParse = Number(/parse;dur=([\d.]+)/.exec(timing)?.[1] ?? NaN);
  const serverUnzip = Number(/unzip;dur=([\d.]+)/.exec(timing)?.[1] ?? 0);
  const rawMB = Number(response.headers.get("X-Raw-Bytes") ?? buffer.byteLength) / 1e6;
  toolpath = decode(buffer);
  viewer.load(toolpath);
  const t2 = performance.now();
  // One frame, waited for on the GPU.
  const firstFrame = viewer.benchmark(1);
  const t3 = performance.now();
  viewer.resetView();
  const h = toolpath.header;
  Object.assign(result, {
    name,
    fileMB: +(file.size / 1e6).toFixed(1),
    compressMs: Math.round(tSend - t0),
    sentMB: +sentMB.toFixed(1),
    serverUnzipMs: Math.round(serverUnzip),
    serverParseMs: Math.round(serverParse),
    requestMs: Math.round(t1 - tSend),
    toolpathMB: +rawMB.toFixed(1),
    uploadToGpuMs: Math.round(t2 - t1),
    firstFrameMs: Math.round(firstFrame),
    totalMs: Math.round(t3 - t0),
    lines: h.lines,
    arcs: h.arcs,
    travels: h.travels,
    layers: h.layers.length,
  });
  top.max = String(h.layers.length - 1);
  top.value = top.max;
  progress.max = String(h.file_size);
  progress.value = progress.max;
  showTop();
  showProgress();
  stats.textContent = [
    `${name}  ${result.fileMB} MB`,
    `gzip in browser  ${result.compressMs} ms (sent ${result.sentMB} MB)`,
    `server unzip     ${result.serverUnzipMs} ms`,
    `server parse     ${result.serverParseMs} ms`,
    `request total    ${result.requestMs} ms (send + parse + receive, toolpath ${result.toolpathMB} MB before gzip)`,
    `decode + to GPU  ${result.uploadToGpuMs} ms`,
    `first frame      ${result.firstFrameMs} ms`,
    `ready after      ${result.totalMs} ms`,
    ``,
    `${h.lines.toLocaleString()} lines, ${h.arcs.toLocaleString()} arc pieces (${h.arc_lines.toLocaleString()} G2/G3)`,
    `${h.travels.toLocaleString()} travels, ${h.layers.length} layers`,
  ].join("\n");
}

function showTop() {
  if (!toolpath) return;
  const z = toolpath.header.layers[Number(top.value)] ?? null;
  $("topText").textContent = z === null ? "" : `${z.toFixed(2)} mm`;
  viewer.setLayerRange(null, z);
}

function showProgress() {
  if (!toolpath) return;
  const at = Number(progress.value);
  const all = at >= toolpath.header.file_size;
  $("progressText").textContent = all ? "all" : `${((at / toolpath.header.file_size) * 100).toFixed(1)} %`;
  viewer.setProgress(all ? null : at);
}

const run = (p: Promise<void>) => p.catch((e) => (stats.textContent = String(e)));
$<HTMLInputElement>("file").addEventListener("change", (e) => {
  const f = (e.target as HTMLInputElement).files?.[0];
  if (f) run(load(f, f.name));
});
$<HTMLSelectElement>("plate").addEventListener("change", (e) => {
  if (current) run(load(current.file, current.name, (e.target as HTMLSelectElement).value));
});
top.addEventListener("input", showTop);
progress.addEventListener("input", showProgress);
$<HTMLSelectElement>("mode").addEventListener("change", (e) => viewer.setColourMode((e.target as HTMLSelectElement).value as ColourMode));
$<HTMLInputElement>("travels").addEventListener("change", (e) => viewer.setTravels((e.target as HTMLInputElement).checked));
$<HTMLInputElement>("ghost").addEventListener("change", (e) => viewer.setGhost((e.target as HTMLInputElement).checked));
document.querySelectorAll<HTMLButtonElement>("[data-look]").forEach((b) =>
  b.addEventListener("click", () => {
    const side = b.dataset.look;
    if (side === "iso") viewer.resetView();
    else viewer.look(side === "top" ? [0, 0, 1] : side === "front" ? [0, -1, 0.0001] : [1, 0, 0.0001]);
  }),
);
$("bench").addEventListener("click", () => {
  const ms = viewer.benchmark(60);
  result.frameMs = +ms.toFixed(1);
  stats.textContent += `\nframe time       ${ms.toFixed(1)} ms (60 frames, turning)`;
});

addEventListener("dragover", (e) => {
  e.preventDefault();
  document.body.classList.add("dragging");
});
addEventListener("dragleave", () => document.body.classList.remove("dragging"));
addEventListener("drop", (e) => {
  e.preventDefault();
  document.body.classList.remove("dragging");
  const f = e.dataTransfer?.files[0];
  if (f) run(load(f, f.name));
});
