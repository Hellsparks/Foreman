// Headless check: the Slicer opens over Models (not Library) from a model's Slice
// button, and closing it leaves Models as it was. Runs against the hand-test server
// (scripts/try-branch-server.sh) with a model whose profile is already in its Library, so
// nothing is downloaded: one MakerWorld page read through the server.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/overlay \
//     MODEL_URL='https://makerworld.com/en/models/2003920#profileId-3119902' node scripts/models-slicer-overlay.cjs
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

const { BASE, TOKEN, OUT, MODEL_URL } = process.env;
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  for (const [label, opts] of [
    ["desktop", { viewport: { width: 1440, height: 900 } }],
    ["phone", { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true }],
  ]) {
    const c = await browser.newContext(opts);
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
    const page = await c.newPage();
    await page.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
    const search = page.locator(".mdl-search__field input, input.mdl-search__field").first();
    await search.waitFor({ timeout: 15000 });
    await search.fill(MODEL_URL);
    await search.press("Enter");
    const slice = page.getByLabel("Model detail", { exact: true }).getByRole("button", { name: "Slice", exact: true });
    try {
      await slice.waitFor({ timeout: 30000 });
    } catch (e) {
      await page.screenshot({ path: path.join(OUT, `${label}-no-slice-button.png`) });
      throw e;
    }
    await page.waitForTimeout(800);
    await slice.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 }).catch(() => {});
    await page.waitForTimeout(2500);
    await page.screenshot({ path: path.join(OUT, `${label}-slicer-over-models.png`) });
    ok(await dlg.isVisible(), `${label}: Slicer opens as an overlay`);
    ok(new URL(page.url()).pathname.startsWith("/models"), `${label}: still on /models (${new URL(page.url()).pathname})`);
    const parts = await dlg.locator('[aria-label="Parts and filament"]').innerText().catch(() => "");
    ok(/Reindeer|3mf/i.test(parts), `${label}: the imported file is preloaded`);
    await dlg.getByRole("button", { name: "Close", exact: true }).click();
    await page.waitForTimeout(800);
    // A slice-free close may ask nothing; if it asks to discard, confirm.
    const discard = page.getByRole("button", { name: /Discard|Close anyway/ });
    if (await discard.isVisible().catch(() => false)) await discard.click();
    await page.waitForTimeout(800);
    ok(!(await dlg.isVisible().catch(() => false)), `${label}: Slicer closes`);
    ok(await slice.isVisible(), `${label}: the model is still open on Models after closing`);
    await page.screenshot({ path: path.join(OUT, `${label}-after-close.png`) });
    await c.close();
    await new Promise((r) => setTimeout(r, 1500));
  }
  await browser.close();
  console.log(failed ? `${failed} check(s) failed` : "all checks passed");
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  ${e.message}`);
  process.exit(1);
});
