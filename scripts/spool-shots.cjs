// The spool view: compact, edited where shown. Runs against the server on BASE
// (default :9090). READ-ONLY: menus and inputs are opened, nothing is saved.
//   node scripts/spool-shots.cjs      Output: .dev-logs/spool/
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
const SPOOL = process.env.SPOOL || "13";
const OUT = path.join(ROOT, ".dev-logs", "spool");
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
  for (const [name, viewport, phone] of [["spool-phone", { width: 390, height: 844 }, true], ["spool-desk", { width: 1440, height: 900 }, false]]) {
    const c = await browser.newContext({ viewport, deviceScaleFactor: phone ? 2 : 1, hasTouch: phone, isMobile: phone, serviceWorkers: "block" });
    await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.goto(`${BASE}/filament?spool=${SPOOL}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(2200);
    const view = page.locator(".spool-insp.si");
    ok(await view.isVisible(), `${name}: the spool opens`);
    await page.screenshot({ path: path.join(OUT, `${name}.png`) });
    ok((await view.getByRole("button", { name: /Edit spool|Measure/ }).count()) === 0, `${name}: no "Edit spool" or "Measure"`);
    ok((await view.locator("section[aria-label=Weight]").count()) === 1, `${name}: one Weight box`);
    ok((await view.getByRole("button", { name: "Edit price" }).count()) === 0, `${name}: price is read-only`);
    const overflow = await view.evaluate((el) => el.scrollWidth - el.clientWidth);
    ok(overflow <= 0, `${name}: nothing spills sideways (${overflow})`);

    await view.getByRole("button", { name: "Change location" }).click();
    await page.waitForTimeout(400);
    ok((await page.getByRole("menuitem", { name: "New location…" }).count()) === 1, `${name}: location is a picker`);
    await page.screenshot({ path: path.join(OUT, `${name}-location.png`) });
    await view.locator(".spool-insp__name").click(); // outside the menu closes it

    await view.getByRole("button", { name: "Edit comment" }).click();
    ok(await view.getByRole("textbox", { name: "Comment" }).isVisible(), `${name}: the comment edits in place`);
    await view.getByRole("button", { name: "Cancel" }).click();

    await view.getByRole("button", { name: "More spool actions" }).click();
    await page.waitForTimeout(400);
    const items = await page.getByRole("menuitem").allInnerTexts();
    ok(["Edit filament", "Clone…", "Archive…"].every((t) => items.includes(t)), `${name}: ⋯ holds ${items.join(", ")}`);
    await c.close();
  }
  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
