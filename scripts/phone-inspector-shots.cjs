// Phone file inspector and Fleet filter row, at 390 and 360 px. Runs against the
// server on BASE (default :9090) without restarting it. READ-ONLY.
//   node scripts/phone-inspector-shots.cjs      Output: .dev-logs/phone-inspector/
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
const OUT = path.join(ROOT, ".dev-logs", "phone-inspector");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  for (const width of [390, 360]) {
    const suffix = width === 390 ? "" : "-360";
    const c = await browser.newContext({ viewport: { width, height: 844 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true, serviceWorkers: "block" });
    await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));

    await page.goto(`${BASE}/fleet`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(2000);
    const row = await page.locator(".cockpit-pchips").evaluate((el) => ({
      over: el.scrollWidth - el.clientWidth,
      page: document.documentElement.scrollWidth - innerWidth,
      tops: new Set([...el.children].map((b) => Math.round(b.getBoundingClientRect().top))).size,
      clipped: [...el.children].filter((b) => b.scrollWidth > b.clientWidth).length,
    }));
    ok(row.over <= 0 && row.page <= 0 && row.tops === 1 && row.clipped === 0, `${width}: filter chips fit one row (${JSON.stringify(row)})`);
    await page.screenshot({ path: path.join(OUT, `fleet-header-phone${suffix}.png`) });

    await page.goto(`${BASE}/library`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1800);
    // Open folders until a print file is listed, then select it.
    const file = page.getByText(/\.(gcode|3mf)$/i).first();
    for (let i = 0; i < 3 && !(await file.isVisible().catch(() => false)); i++) {
      await page.getByText("Foreman samples").first().dblclick();
      await page.waitForTimeout(1200);
    }
    await file.tap();
    await page.waitForTimeout(1500);
    const panel = page.locator(".edge-panel--right[data-open='true']");
    ok((await panel.count()) === 1, `${width}: a file opens its inspector`);
    const box = await panel.boundingBox();
    ok(box && box.width >= width - 1, `${width}: the inspector is full width`);
    ok((await page.locator(".edge-tab").count()) === 0, `${width}: no side grab tab`);
    const h = await panel.evaluate((el) => ({ content: el.scrollHeight, view: el.clientHeight }));
    console.log(`      inspector height ${h.content} px of ${h.view}`);
    await page.screenshot({ path: path.join(OUT, `inspector-phone${suffix}.png`) });
    await page.getByRole("button", { name: "More file actions" }).tap();
    await page.waitForTimeout(400);
    ok(await page.getByRole("menuitem", { name: "Download" }).isVisible(), `${width}: ⋯ menu shows over the sheet`);
    await page.touchscreen.tap(width / 2, 30); // outside the menu
    await page.waitForTimeout(300);
    await page.getByRole("button", { name: "Close", exact: true }).tap();
    await page.waitForTimeout(500);
    ok((await panel.count()) === 0, `${width}: the close icon closes it`);
    ok(new URL(page.url()).pathname === "/library", `${width}: and stays on the Library`);

    const cdp = await c.newCDPSession(page);
    const touch = (type, x, y) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
    const swipe = async (x0, y0, x1, y1) => {
      await touch("touchStart", x0, y0);
      for (let i = 1; i <= 6; i++) await touch("touchMove", x0 + ((x1 - x0) * i) / 6, y0 + ((y1 - y0) * i) / 6);
      await touch("touchEnd");
      await page.waitForTimeout(700);
    };
    const reopen = async () => {
      await file.tap();
      await page.waitForTimeout(900);
    };
    for (const [name, x0, x1] of [["right", 60, 260], ["left", 280, 80]]) {
      await reopen();
      await swipe(x0, 600, x1, 610);
      ok((await panel.count()) === 0, `${width}: swipe ${name} closes it`);
    }
    await reopen();
    await swipe(200, 700, 180, 450);
    ok((await panel.count()) === 1, `${width}: a vertical swipe does not`);
    await page.goBack();
    await page.waitForTimeout(700);
    ok((await panel.count()) === 0 && new URL(page.url()).pathname === "/library", `${width}: back closes it and stays on the Library`);
    ok(errors.length === 0, `${width}: no page errors ${errors.join("; ")}`);
    await c.close();
  }
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
