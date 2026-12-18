// Headless check of a multi-plate 3MF project in the Slicer (on the hand-test server,
// scripts/try-branch-server.sh): Prepare shows a tab per plate of the file, switching
// tabs changes what is drawn, Auto-arrange starts off, the status says "1 project ·
// N plates", the quality starts on a 0.20 mm one, and the file's filaments each get a pick.
// Slicing is left to scripts/slice-3mf-plates-probe.sh (minutes per run).
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/project-plates FILE=119 PLATES=7 \
//     node scripts/project-plates-ui-check.cjs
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

const { BASE, TOKEN, OUT } = process.env;
const FILE = Number(process.env.FILE ?? 119);
const PLATES = Number(process.env.PLATES ?? 7);
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const slice = page.getByRole("button", { name: "Slice", exact: true }).first();
    await slice.waitFor({ timeout: 20000 });
    await slice.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    const tabs = dlg.getByRole("group", { name: "Plates in the file" }).getByRole("button");
    await tabs.first().waitFor({ timeout: 30000 });
    ok((await tabs.count()) === PLATES, `Prepare shows ${PLATES} plate tabs (got ${await tabs.count()})`);
    const name = (await dlg.locator(".slx-plates__name").textContent().catch(() => "")) ?? "";
    ok(name.length > 0 && !/&\w+;/.test(name), `the shown plate's name from the file, entities resolved ("${name}")`);
    ok((await tabs.first().getAttribute("aria-pressed")) === "true", "plate 1 is shown first");
    await page.waitForTimeout(1500);
    const status = (await dlg.locator("footer").textContent()) ?? "";
    ok(status.includes(`1 project · ${PLATES} plates`), `status says "1 project · ${PLATES} plates"`);
    const arrange = dlg.getByRole("checkbox", { name: /Auto-arrange/i });
    ok(!(await arrange.isChecked()), "Auto-arrange starts off for a 3MF project");
    const bar = await dlg.getByRole("group", { name: "Plates in the file" }).boundingBox();
    const last = await tabs.nth(PLATES - 1).boundingBox();
    ok(!!bar && !!last && last.x + last.width <= bar.x + bar.width + 1, "every plate tab fits in the bar");
    const quality = (await dlg.getByLabel(/Quality/i).first().textContent().catch(() => "")) ?? "";
    ok(/0\.20mm/.test(quality), `quality starts on 0.20 mm ("${quality.trim().slice(0, 40)}")`);
    const fils = dlg.getByRole("list", { name: "The file's filaments" }).locator("li");
    ok((await fils.count()) >= 2, `each of the file's filaments gets a pick (${await fils.count()})`);
    await page.screenshot({ path: path.join(OUT, "1-plate1.png") });
    // Another plate draws other objects (the part size line changes with it).
    const meta = dlg.locator(".slx-part__meta").first();
    const before = await page.locator(".slx-canvas canvas").first().screenshot();
    await tabs.nth(1).click();
    await page.waitForTimeout(800);
    ok((await tabs.nth(1).getAttribute("aria-pressed")) === "true", "clicking Plate 2 selects it");
    const after = await page.locator(".slx-canvas canvas").first().screenshot();
    ok(!before.equals(after), "the bed shows other objects on plate 2");
    ok(((await meta.textContent()) ?? "").includes(`${PLATES} plates`), "the part says it keeps the file's plates");
    await page.screenshot({ path: path.join(OUT, "2-plate2.png") });
    // The plate picker follows: picking "Plate 5 only" shows plate 5.
    const pick = dlg.getByLabel("Plates to slice");
    if (await pick.count()) {
      await pick.click();
      await page.getByRole("option", { name: /^Plate 5 only/ }).click();
      await page.waitForTimeout(500);
      ok((await tabs.nth(4).getAttribute("aria-pressed")) === "true", '"Plate 5 only" shows plate 5');
    } else ok(false, "plate picker shown");
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
