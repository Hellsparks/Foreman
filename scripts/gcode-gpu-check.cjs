// Headless check of the gcode-gpu demo: starts the demo server, loads each G-code
// file given, prints its timings as JSON and saves screenshots to .dev-logs/gcode-gpu/.
// Build first (scripts/gcode-gpu-demo.sh check does both).
//
//   node scripts/gcode-gpu-check.cjs FILE.gcode [...]
// Env: PORT (default 9300), PLAYWRIGHT (path to the playwright module).
const { spawn } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

function loadPlaywright() {
  if (process.env.PLAYWRIGHT) return require(process.env.PLAYWRIGHT);
  try {
    return require("playwright");
  } catch {
    const npx = path.join(os.homedir(), ".npm", "_npx");
    for (const d of fs.existsSync(npx) ? fs.readdirSync(npx) : []) {
      const p = path.join(npx, d, "node_modules", "playwright");
      if (fs.existsSync(p)) return require(p);
    }
    throw new Error("playwright not found: set PLAYWRIGHT");
  }
}

const ROOT = path.resolve(__dirname, "..");
const PORT = process.env.PORT || "9300";
const BASE = `http://127.0.0.1:${PORT}`;
const OUT = path.join(ROOT, ".dev-logs", "gcode-gpu");
const SERVER = path.join(ROOT, "target", "gcode-gpu", "release", "gcode-gpu-demo");

async function waitUp() {
  for (let i = 0; i < 50; i++) {
    try {
      if ((await fetch(BASE + "/")).ok) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("demo server did not start");
}

async function main() {
  const files = process.argv.slice(2);
  if (!files.length) throw new Error("give at least one G-code file");
  fs.mkdirSync(OUT, { recursive: true });
  const server = spawn(SERVER, ["--port", PORT], { stdio: "ignore" });
  let browser;
  try {
    await waitUp();
    const { chromium } = loadPlaywright();
    browser = await chromium.launch({ args: ["--ignore-gpu-blocklist", "--enable-gpu", "--use-angle=vulkan", "--enable-features=Vulkan"] });
    const page = await browser.newPage({ viewport: { width: 1280, height: 860 } });
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.goto(BASE + "/");
    await page.waitForTimeout(300);
    if (!(await page.evaluate(() => !!window.demo))) throw new Error("page did not start: " + errors.join(" | "));
    const gpu = await page.evaluate(() => {
      const gl = document.createElement("canvas").getContext("webgl2");
      const ext = gl && gl.getExtension("WEBGL_debug_renderer_info");
      return ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : "unknown";
    });
    console.log(JSON.stringify({ gpu }));
    for (const file of files) {
      const stem = path.basename(path.dirname(path.dirname(file))) + "-" + path.basename(file).replace(/\W+/g, "_");
      await page.setInputFiles("#file", file);
      await page.waitForFunction(() => window.demo.result.totalMs !== undefined || /Error|error/.test(document.getElementById("stats").textContent), null, { timeout: 120000 });
      const frameMs = await page.evaluate(() => window.demo.viewer.benchmark(30));
      await page.evaluate(() => window.demo.viewer.resetView());
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(OUT, `${stem}-1-whole.png`) });
      // Half printed: the ghost shows the rest.
      await page.evaluate(() => {
        const p = document.getElementById("progress");
        p.value = String(Math.round(Number(p.max) * 0.5));
        p.dispatchEvent(new Event("input"));
      });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(OUT, `${stem}-2-half-printed.png`) });
      // Back to all, cut at a third of the height, close up from above: arcs show here.
      await page.evaluate(() => {
        const p = document.getElementById("progress");
        p.value = p.max;
        p.dispatchEvent(new Event("input"));
        const t = document.getElementById("top");
        t.value = String(Math.round(Number(t.max) / 3));
        t.dispatchEvent(new Event("input"));
        const v = window.demo.viewer;
        v.look([0.2, -0.5, 1]);
        v.distance *= 0.25;
        v.redraw();
      });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(OUT, `${stem}-3-cut-closeup.png`) });
      const result = await page.evaluate(() => ({ ...window.demo.result }));
      console.log(JSON.stringify({ ...result, frameMs: +frameMs.toFixed(1) }));
      await page.evaluate(() => {
        const t = document.getElementById("top");
        t.value = t.max;
        t.dispatchEvent(new Event("input"));
      });
    }
    if (errors.length) console.log(JSON.stringify({ errors }));
  } finally {
    if (browser) await browser.close();
    server.kill();
  }
}

main().catch((e) => {
  console.error("FAIL", e.message);
  process.exit(1);
});
