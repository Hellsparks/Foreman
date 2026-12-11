// Headless shots of the Bambu UI pieces: Send (plate picker + Bambu options), the A1 printer
// page with the live camera, and the send-only console label. READ-ONLY: it never presses Send.
//   node scripts/bambu-ui-shots.cjs        (needs Foreman on BASE, default http://127.0.0.1:9090)
// Env: BASE, PRINTER_ID (default 4), FILE (search text, default "knob").
// Output: .dev-logs/bambu-ui/*.png and PASS/FAIL lines.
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
const PID = process.env.PRINTER_ID || "4";
const FILE = process.env.FILE || "knob";
const OUT = path.join(ROOT, ".dev-logs", "bambu-ui");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};
const shot = (page, name) => page.screenshot({ path: path.join(OUT, name) });

(async () => {
  const pw = loadPlaywright();
  const browser = await pw.chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1500, height: 950 } });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  await c.addInitScript(() => localStorage.setItem("foreman.live.consoleOpen", "true"));
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  // ---- 1. Printer page: live camera + console ----
  await page.goto(`${BASE}/printer/${PID}`, { waitUntil: "domcontentloaded" });
  const cam = page.locator("img[alt$='live view']").first();
  await cam.waitFor({ timeout: 20000 }).catch(() => {});
  await page.waitForTimeout(6000);
  const camInfo = await cam.evaluate((i) => ({ w: i.naturalWidth, h: i.naturalHeight, src: i.getAttribute("src") })).catch(() => null);
  console.log("camera img:", JSON.stringify(camInfo));
  ok(!!camInfo && camInfo.w > 0, "live camera image has decoded frames (naturalWidth > 0)");
  await page.getByRole("button", { name: "Console", exact: true }).click().catch(() => {});
  await page.waitForTimeout(800);
  const note = page.getByText("Send-only — no replies from the printer.");
  ok(await note.isVisible().catch(() => false), "console shows the send-only label");
  const hint = page.getByText("Send-only: commands are sent, but this printer never replies.");
  ok(await hint.isVisible().catch(() => false), "console placeholder says commands are sent without replies");
  await shot(page, "printer-camera-console.png");

  // ---- 1b. Spools tab: the AMS slots take a spool assigned in Foreman ----
  await page.getByRole("tab", { name: "Spools" }).or(page.getByRole("button", { name: "Spools", exact: true })).first().click().catch(() => {});
  await page.waitForTimeout(1500);
  ok(await page.getByText("AMS 1 · slot 3").first().isVisible().catch(() => false), "Spools tab lists the AMS slots");
  ok(!(await page.getByText("Read-only while the printer is in cloud mode").first().isVisible().catch(() => false)), "no 'read-only' note on the Bambu slots");
  await shot(page, "printer-spools.png");

  // ---- 2. Send dialog: plate picker + Bambu options ----
  await page.goto(`${BASE}/fleet`, { waitUntil: "domcontentloaded" });
  await page.getByRole("button", { name: /^\s*send\b/i }).first().click().catch(() => {});
  const dlg = page.getByRole("dialog");
  await dlg.waitFor({ timeout: 10000 }).catch(() => {});
  ok(await dlg.isVisible().catch(() => false), "Send dialog opens");
  await dlg.getByRole("searchbox").or(dlg.getByLabel("Search print files")).first().fill(FILE).catch(() => {});
  await page.waitForTimeout(800);
  await shot(page, "send-1-file-step.png");
  await dlg.getByText(new RegExp(FILE, "i")).first().click().catch(() => {});
  await page.waitForTimeout(1500);
  const plate = dlg.getByLabel("Plate", { exact: true });
  ok(await plate.isVisible().catch(() => false), "plate picker is visible");
  if (await plate.isVisible().catch(() => false)) {
    const opts = await plate.locator("option").allTextContents();
    console.log("plate options:", JSON.stringify(opts));
    ok(opts.length >= 2, "plate picker lists the file's plates");
  }
  const opt = dlg.getByRole("group", { name: "Bambu print options" });
  ok(await opt.isVisible().catch(() => false), "Bambu print options are visible");
  if (await opt.isVisible().catch(() => false)) console.log("bambu options:", JSON.stringify((await opt.innerText()).replace(/\s+/g, " ")));
  await shot(page, "send-2-printer-step.png");
  ok(errors.length === 0, `no page errors${errors.length ? ": " + errors[0] : ""}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
