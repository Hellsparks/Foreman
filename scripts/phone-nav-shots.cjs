// Phone bottom-bar sheets with real touch events: bash scripts/ui-shoot.sh scripts/phone-nav-shots.cjs
// READ-ONLY. Output: .dev-logs/phone-nav/*.png and PASS/FAIL lines.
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
const OUT = path.join(ROOT, ".dev-logs", "phone-nav");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true, serviceWorkers: "block" });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const cdp = await c.newCDPSession(page);
  const touch = (type, x, y) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  const drag = async (x, from, to) => {
    await touch("touchStart", x, from);
    for (let i = 1; i <= 6; i++) await touch("touchMove", x, from + ((to - from) * i) / 6);
    await touch("touchEnd");
    // Short on purpose: one tap right after a swipe has to work.
    await page.waitForTimeout(250);
  };
  const centre = async (label) => {
    const b = await page.locator(".phone-nav__btn", { hasText: label }).boundingBox();
    return [b.x + b.width / 2, b.y + b.height / 2];
  };
  const sheet = page.locator(".phone-sheet--nav");
  const isOpen = async () => (await sheet.getAttribute("data-open")) === "true";
  const swipeUp = async (label) => {
    const [x, y] = await centre(label);
    await drag(x, y, y - 90);
  };
  const where = () => new URL(page.url()).pathname;

  await page.goto(`${BASE}/fleet`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2000);
  ok((await page.locator(".edge-tab--left").count()) === 0, "no left drawer tab");

  await swipeUp("Jobs");
  ok((await isOpen()) && where() === "/fleet", "swipe up on Jobs opens its sheet without leaving Fleet");
  ok(/Queue[\s\S]*History[\s\S]*Stats/.test(await sheet.innerText()), "Jobs sheet lists Queue, History, Stats");
  await sheet.locator(".phone-sheet__link", { hasText: "History" }).tap();
  await page.waitForTimeout(1200);
  ok(where() === "/jobs" && !(await isOpen()), "tapping History goes to Jobs and closes the sheet");

  await swipeUp("Jobs");
  ok((await sheet.locator('[role="tab"][aria-selected="true"]').innerText()) === "History", "the current section is highlighted");
  await page.screenshot({ path: path.join(OUT, "nav-sheet-jobs.png") });
  const head = await sheet.locator(".phone-sheet__head").boundingBox();
  await drag(head.x + 60, head.y + head.height / 2, head.y + 250);
  ok(!(await isOpen()), "swipe down closes");

  const [fx, fy] = await centre("Filament");
  await page.evaluate(() => {
    window.__ev = [];
    for (const t of ["pointerdown", "pointerup", "pointercancel", "touchend", "contextmenu", "click"])
      addEventListener(t, (e) => window.__ev.push(`${t}:${String(e.target.className).slice(0, 30)}`), true);
  });
  await touch("touchStart", fx, fy);
  await page.waitForTimeout(800);
  const held = await isOpen();
  await touch("touchEnd");
  await page.waitForTimeout(500);
  const after = await isOpen();
  console.log("long press:", held, after, where(), JSON.stringify(await page.evaluate(() => window.__ev)));
  ok(after && where() === "/jobs", "long press opens the sheet and does not navigate");
  await page.touchscreen.tap(195, 40);
  await page.waitForTimeout(400);
  ok(!(await isOpen()), "tapping the backdrop closes");

  await page.locator(".phone-nav__btn", { hasText: "Filament" }).tap();
  await page.waitForTimeout(1000);
  ok(where() === "/filament" && !(await isOpen()), "a tap still goes to the section");

  await page.goto(`${BASE}/tools?tab=export`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1500);
  await swipeUp("More");
  ok(/Library[\s\S]*Projects[\s\S]*Service[\s\S]*Tools[\s\S]*Calibration[\s\S]*Settings/.test(await sheet.innerText()), "More sheet lists the sections and sub-pages");
  await page.screenshot({ path: path.join(OUT, "nav-sheet-more.png") });
  await page.keyboard.press("Escape");

  await page.goto(`${BASE}/library`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1800);
  await swipeUp("More");
  ok(/Trash/.test(await sheet.innerText()), "on Library, the sheet holds its locations");
  await page.screenshot({ path: path.join(OUT, "nav-sheet-library.png") });
  await page.keyboard.press("Escape");

  await page.goto(`${BASE}/fleet`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1500);
  await swipeUp("Fleet");
  await sheet.locator('a[href^="/printer/"]').first().tap();
  await page.waitForTimeout(2000);
  await swipeUp("Fleet");
  ok(/Live[\s\S]*Config/.test(await sheet.innerText()), "on a printer page, the Fleet sheet holds its sections");
  await page.screenshot({ path: path.join(OUT, "nav-sheet-printer.png") });
  await sheet.locator('[role="tab"]', { hasText: "Config" }).tap();
  await page.waitForTimeout(600);
  ok(!(await isOpen()), "choosing a printer section closes the sheet");

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
