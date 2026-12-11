// Headless shots for the filament engine UI (run by scripts/usage-check.sh).
// READ-ONLY apart from the one reweigh it presses on its own scratch server.
// Output: .dev-logs/usage-ui/*.png and PASS/FAIL lines.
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

const { BASE, SPOOL, SPOOL_LOW, TOKEN, OUT } = process.env;
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1500, height: 950 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  await page.goto(`${BASE}/filament`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2000);
  const body = await page.locator("body").innerText();
  ok(/≈ 455 g|≈ 4\d\d g \(4\d\d-4\d\d\)/.test(body), "Spools list shows a range chip for the reweighed/ranged spool");
  ok(/≈ 30 g \(20-40\)/.test(body), "Spools list shows '≈ 30 g (20-40)' for the low spool");
  await page.screenshot({ path: path.join(OUT, "spool-chip-range.png") });

  await page.goto(`${BASE}/filament?spool=${SPOOL_LOW}`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1500);
  const insp = page.getByRole("region", { name: "Reweigh" }).or(page.locator("section[aria-label=Reweigh]")).first();
  ok(await insp.isVisible().catch(() => false), "spool inspector has the Reweigh section");
  await page.screenshot({ path: path.join(OUT, "spool-inspector-reweigh.png") });
  await page.getByLabel("Filament left, in grams").fill("33");
  await page.getByRole("button", { name: "Reweigh", exact: true }).click();
  await page.waitForTimeout(1500);
  const after = await page.locator("body").innerText();
  ok(!/≈ 30 g \(20-40\)/.test(after) && /33 g/.test(after), "after Reweigh the range is gone and the spool shows 33 g");
  await page.screenshot({ path: path.join(OUT, "spool-after-reweigh.png") });

  await page.goto(`${BASE}/settings/filament`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1800);
  ok(await page.getByLabel("Slicer estimate error").isVisible().catch(() => false), "Settings → Filament has the usage accuracy fields");
  await page.screenshot({ path: path.join(OUT, "settings-usage-accuracy.png") });

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
