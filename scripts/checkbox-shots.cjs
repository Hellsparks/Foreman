// Headless check that every checkbox in the UI is the Fieldwork control (ui/Checkbox), not the browser's.
//   node scripts/checkbox-shots.cjs        (needs Foreman on BASE, default http://127.0.0.1:9090)
// READ-ONLY: it opens pages and dialogs, never presses Print, Save or Send.
// Output: .dev-logs/checkbox-ui/*.png and PASS/FAIL lines.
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
const OUT = path.join(ROOT, ".dev-logs", "checkbox-ui");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};

// Every checkbox on the page: inside label.fw-control--check and drawn without the native look.
const audit = (page) =>
  page.evaluate(() => {
    const boxes = [...document.querySelectorAll('input[type="checkbox"]')];
    const bad = boxes.filter((i) => {
      const l = i.closest("label");
      return !l || !l.classList.contains("fw-control--check") || getComputedStyle(i).appearance !== "none";
    });
    return { total: boxes.length, bad: bad.map((i) => (i.closest("label")?.className || "no-label") + " | " + (i.getAttribute("aria-label") || i.parentElement?.textContent?.trim().slice(0, 40))) };
  });

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1500, height: 950 } });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  const visit = async (name, url, prep) => {
    await page.goto(`${BASE}${url}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1800);
    if (prep) await prep().catch((e) => console.log(`  (prep for ${name}: ${String(e).split("\n")[0]})`));
    await page.waitForTimeout(800);
    const a = await audit(page);
    ok(a.bad.length === 0, `${name}: ${a.total} checkbox(es), ${a.bad.length} not Fieldwork ${a.bad.join("; ")}`);
    await page.screenshot({ path: path.join(OUT, `${name}.png`) });
    return a.total;
  };

  const counts = {};
  counts.settings = await visit("settings-security", "/settings");
  for (const tab of ["Backup", "Appearance", "Theme", "Filament", "Printers"]) {
    counts[tab] = await visit(`settings-${tab.toLowerCase()}`, "/settings", async () => {
      await page.getByRole("tab", { name: tab }).or(page.getByRole("button", { name: tab, exact: true })).or(page.getByRole("link", { name: tab, exact: true })).first().click({ timeout: 3000 });
    });
  }
  counts.service = await visit("service", "/service");
  counts.printerConfig = await visit("printer-config", "/printer/4", async () => {
    await page.getByRole("tab", { name: "Config" }).or(page.getByRole("button", { name: "Config", exact: true })).first().click({ timeout: 3000 });
  });
  counts.library = await visit("library", "/library");
  counts.fleetAdd = await visit("fleet-add-printer", "/", async () => {
    await page.getByRole("button", { name: /Add printer/i }).first().click({ timeout: 3000 });
  });
  counts.send = await visit("send-dialog", "/fleet", async () => {
    await page.getByRole("button", { name: /^\s*send\b/i }).first().click({ timeout: 5000 });
    const dlg = page.getByRole("dialog");
    await dlg.waitFor({ timeout: 10000 });
    await dlg.getByRole("searchbox").or(dlg.getByLabel("Search print files")).first().fill("knob");
    await page.waitForTimeout(800);
    await dlg.getByText(/knob/i).first().click({ timeout: 5000 });
    await dlg.getByText("Plate is clear", { exact: false }).first().waitFor({ timeout: 8000 });
  });

  ok(counts.send >= 4, `Send dialog shows the plate checkbox and the 3 Bambu options (found ${counts.send})`);
  ok(errors.length === 0, `no page errors ${errors.join(" | ")}`);
  console.log("checkbox counts:", JSON.stringify(counts));
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
