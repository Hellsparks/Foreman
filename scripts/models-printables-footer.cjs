// Headless look at a Printables model's footer in the web app, signed out of Printables
// (doc 24 W6d): Open on Printables + sign-in, and the hint about the desktop app. One
// Printables page read through the server. Writes $OUT/printables-footer.png.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=… node scripts/models-printables-footer.cjs
const fs = require("fs");
const os = require("os");
const path = require("path");

function loadPlaywright() {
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
(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  await page.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
  const search = page.locator(".mdl-search__field input, input.mdl-search__field").first();
  await search.waitFor({ timeout: 15000 });
  await search.fill("https://www.printables.com/model/359285-klamma-locking-cable-clip");
  await search.press("Enter");
  const panel = page.getByLabel("Model detail", { exact: true });
  await panel.getByText("desktop app", { exact: false }).first().waitFor({ timeout: 30000 }).catch(() => {});
  await page.waitForTimeout(1500);
  await page.screenshot({ path: path.join(OUT, "printables-footer.png") });
  const text = await panel.innerText();
  const ok = (c, m) => console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  ok(/Foreman desktop app imports without an account/.test(text), "web footer names the desktop app's way");
  ok(/Open on Printables/.test(text), "Open on Printables is offered");
  ok(!/Download on Printables/.test(text), "no download-window button in a browser");
  await browser.close();
})().catch((e) => {
  console.log(`FAIL  ${e.message}`);
  process.exit(1);
});
