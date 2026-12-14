// The Locations tab: cards. Runs against the server on BASE (default :9090).
// READ-ONLY: menus and forms are opened, nothing is saved.
//   node scripts/location-shots.cjs      Output: .dev-logs/locations/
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
const OUT = path.join(ROOT, ".dev-logs", "locations");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const errors = [];
  for (const [name, viewport, phone] of [["phone", { width: 390, height: 844 }, true], ["desk", { width: 1440, height: 900 }, false]]) {
    const c = await browser.newContext({ viewport, deviceScaleFactor: phone ? 2 : 1, hasTouch: phone, isMobile: phone, serviceWorkers: "block" });
    await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.goto(`${BASE}/filament?tab=locations`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(2200);
    const cards = page.locator(".loc-card");
    ok((await cards.count()) > 0, `${name}: ${await cards.count()} cards`);
    const spill = await page.evaluate(() => document.getElementById("main-content").scrollWidth - document.getElementById("main-content").clientWidth);
    ok(spill <= 0, `${name}: nothing spills sideways (${spill})`);
    await page.screenshot({ path: path.join(OUT, `${name}.png`) });

    await page.locator(".ui-fbar__primary button", { hasText: "Add location" }).click();
    ok(await page.getByRole("textbox", { name: "Location name" }).isVisible(), `${name}: "Add location" sits in the filter row and opens a card`);
    await page.locator(".loc-form").getByRole("button", { name: "Cancel" }).click();

    await page.getByRole("button", { name: /^Actions for / }).first().click();
    await page.waitForTimeout(400);
    const items = await page.getByRole("menuitem").allInnerTexts();
    ok(items.some((t) => t === "Rename") && items.some((t) => t.startsWith("Move all")) && items.some((t) => t.startsWith("Delete")), `${name}: ⋯ holds ${items.join(", ")}`);
    await page.locator(".loc-card__sum").first().click();

    const swatch = page.locator(".loc-sw:not(.loc-sw--more)").first();
    if (await swatch.count()) {
      await swatch.click();
      await page.waitForTimeout(900);
      ok(await page.locator(".spool-insp.si").isVisible(), `${name}: a swatch opens its spool`);
    }
    await c.close();
  }
  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
