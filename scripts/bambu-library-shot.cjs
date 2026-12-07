// Headless shot of Library -> PRINTERS -> the Bambu (read-only: lists the SD card).
//   bash scripts/ui-shoot.sh scripts/bambu-library-shot.cjs
// Env: BASE, ENGINE (chromium), PRINTER (button text, default "bambu").
// Output: .dev-logs/bambu-library/library-bambu.png
const { execFileSync } = require("child_process");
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
    throw new Error("playwright not found");
  }
}

const ROOT = path.resolve(__dirname, "..");
const BASE = process.env.BASE || "http://127.0.0.1:9090";
const NAME = process.env.PRINTER || "bambu";
const OUT = path.join(ROOT, ".dev-logs", "bambu-library");
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] })
  .toString()
  .trim();
fs.mkdirSync(OUT, { recursive: true });

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};

(async () => {
  const pw = loadPlaywright();
  const browser = await pw.chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1400, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  await page.goto(`${BASE}/library`, { waitUntil: "networkidle" });
  const nav = page.locator("nav.fw-browser-locations");
  await nav.waitFor({ timeout: 15000 });
  await nav.getByRole("button", { name: new RegExp(`^\\s*\\S*\\s*${NAME}\\b`, "i") }).first().click();
  await page.waitForTimeout(500);
  const sd = page.getByText("Blank_plate_1.gcode.3mf").first();
  await sd.waitFor({ timeout: 20000 }).catch(() => {});
  ok(await sd.isVisible().catch(() => false), "SD card listing shows Blank_plate_1.gcode.3mf");
  ok(await page.getByText("timelapse", { exact: true }).first().isVisible().catch(() => false), "folder 'timelapse' listed");
  await page.screenshot({ path: path.join(OUT, "library-bambu.png") });
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
