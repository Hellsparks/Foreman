// Headless check of the model browser's fit verdicts (on the hand-test server,
// scripts/try-branch-server.sh): a MakerWorld model whose profiles fit both the A1
// (named "bambu") and the X2D says so for every profile and for the whole model. No site
// traffic: the model's details come from DETAIL (a saved /api/models-web/model answer),
// the site's feeds are refused, and the printers' models are faked in the browser.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/model-fits DETAIL=…/mw-3796027.json \
//     MODEL=3796027 node scripts/model-fits-ui-check.cjs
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

const { BASE, TOKEN, OUT, DETAIL } = process.env;
const MODEL = process.env.MODEL ?? "3796027";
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
  const json = (route, body) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  const detail = fs.readFileSync(DETAIL, "utf8");
  // Nothing reaches MakerWorld or Printables.
  await page.route("**/api/models-web/**", (r) => {
    const u = r.request().url();
    if (u.includes("/resolve-url")) return json(r, { site: "makerworld", model_id: MODEL, profile_id: null });
    if (u.includes(`/model/makerworld/${MODEL}`)) return r.fulfill({ status: 200, contentType: "application/json", body: detail });
    if (/\/(sites|health|makerworld\/usage)/.test(u)) return r.continue();
    return r.abort();
  });
  await page.route("**/api/printers/*/capabilities", (r) => {
    const id = r.request().url().match(/printers\/(\d+)\//)?.[1];
    const model = { 4: "A1", 10: "X2D" }[id];
    return model ? json(r, { printer_model: model, nozzle_diameter: 0.4 }) : r.continue();
  });
  try {
    await page.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
    const box = page.getByPlaceholder("Search models or paste a link");
    await box.waitFor({ timeout: 20000 });
    await box.fill(`https://makerworld.com/en/models/${MODEL}`);
    await box.press("Enter");
    const insp = page.getByRole("complementary", { name: "Model detail" });
    const summary = insp.getByLabel("Fits your printers");
    await summary.waitFor({ timeout: 20000 });
    const s = ((await summary.textContent()) ?? "").trim();
    ok(/X2D \(\d+ profiles?\)/.test(s) && /bambu \(A1\) \(\d+ profiles?\)/.test(s), `the model fits both printers ("${s}")`);
    const badges = (await insp.getByRole("radiogroup", { name: "Print profiles" }).locator(".mdl-variant").allTextContents()).map((t) =>
      (t.match(/✔ Fits [^✔⚠✖]*?(?=✔|$|IMPORTED|Plates)/) ?? [""])[0].trim(),
    );
    const both = badges.filter((b) => b.includes("A1") && b.includes("X2D"));
    ok(both.length >= 3, `profiles say they fit both (${JSON.stringify(badges.slice(0, 4))})`);
    ok(badges.some((b) => b === ""), "a profile that fits neither says so (no fit badge)");
    await page.screenshot({ path: path.join(OUT, "1-fits.png") });
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
