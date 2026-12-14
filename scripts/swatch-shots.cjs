// Headless check and shots of the swatch 3D preview (Tools → Swatches).
//   bash scripts/ui-shoot.sh scripts/swatch-shots.cjs
// Read-only: it only previews. Shots: .dev-logs/scratch/swatch3d-{desk,large,phone}.png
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

const root = path.resolve(__dirname, "..");
const OUT = path.join(root, ".dev-logs", "scratch");
const BASE = process.env.BASE || "http://127.0.0.1:9090";
const TOKEN = execFileSync(path.join(root, "target", "debug", "foreman-server"), ["dev-token"], { encoding: "utf8" }).trim();
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const open = async (viewport, extra = {}) => {
    const c = await browser.newContext({ viewport, deviceScaleFactor: 2, ...extra });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    page.on("pageerror", (e) => ok(false, `page error: ${e}`));
    await page.goto(`${BASE}/tools?tab=swatch`, { waitUntil: "domcontentloaded" });
    await page.locator(".sw-view[aria-busy=false] canvas").waitFor({ timeout: 20000 });
    await page.waitForTimeout(800);
    return page;
  };
  const wide = (page) => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);

  const desk = await open({ width: 1400, height: 900 });
  const shot = () => desk.locator(".sw-view").screenshot();
  const before = await shot();
  await desk.getByLabel("Line 2 · colour").fill("Signal Orange");
  await desk.waitForTimeout(300);
  await desk.locator(".sw-view[aria-busy=false]").waitFor({ timeout: 20000 });
  await desk.waitForTimeout(500);
  ok(!before.equals(await shot()), "the preview redraws when the text changes");
  ok((await desk.locator(".sw-view canvas").count()) === 1, "one canvas, redrawn in place");
  await desk.screenshot({ path: path.join(OUT, "swatch3d-desk.png") });

  await desk.getByRole("button", { name: "Enlarge" }).click();
  const dialog = desk.getByRole("dialog");
  await dialog.locator("canvas").waitFor({ timeout: 10000 });
  await desk.waitForTimeout(800);
  ok((await dialog.getByRole("group", { name: "View direction" }).count()) === 1, "the large view has the navigation cube");
  await desk.screenshot({ path: path.join(OUT, "swatch3d-large.png") });
  const top = await dialog.locator(".mv__canvas").screenshot();
  // Seen from above, the front face is edge-on: the chamfer under "top" is what you click.
  await dialog.getByRole("button", { name: "View from top front", exact: true }).click();
  await desk.waitForTimeout(500);
  ok(!top.equals(await dialog.locator(".mv__canvas").screenshot()), "the cube turns the view");
  await desk.screenshot({ path: path.join(OUT, "swatch3d-turned.png") });
  await desk.keyboard.press("Escape");
  ok((await desk.getByRole("dialog").count()) === 0, "Escape closes the large view");

  const phone = await open({ width: 390, height: 844 }, { hasTouch: true, isMobile: true });
  ok((await wide(phone)) <= 0, "phone: no sideways scroll");
  await phone.locator(".sw-view").scrollIntoViewIfNeeded();
  await phone.screenshot({ path: path.join(OUT, "swatch3d-phone.png") });
  await phone.getByRole("button", { name: "Enlarge" }).click();
  await phone.getByRole("dialog").locator("canvas").waitFor({ timeout: 10000 });
  await phone.waitForTimeout(800);
  await phone.screenshot({ path: path.join(OUT, "swatch3d-phone-large.png") });
  await phone.getByRole("button", { name: /Close/ }).click();
  ok((await phone.getByRole("dialog").count()) === 0, "phone: Close leaves the large view");

  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
