// Headless phone check (375 × 812) of the bottom bar's Start print button: a tap opens
// Send, a swipe up opens its sheet with "Send a file…" and Models, and More no longer
// lists Models. On the hand-test server (scripts/try-branch-server.sh); nothing is sent.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/phone-start node scripts/phone-start-sheet-check.cjs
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
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium, devices } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ ...devices["iPhone 13"], viewport: { width: 375, height: 812 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  try {
    await page.goto(`${BASE}/fleet`, { waitUntil: "domcontentloaded" });
    const bar = page.getByRole("navigation", { name: "Main" });
    const start = bar.getByRole("button", { name: "Start print" });
    await start.waitFor({ timeout: 20000 });
    const sheet = page.locator(".phone-sheet--nav");

    // Swipe up on Start print.
    const b = await start.boundingBox();
    const x = b.x + b.width / 2;
    const y = b.y + b.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 1, y - 20, { steps: 3 });
    await page.mouse.move(x + 2, y - 60, { steps: 3 });
    await page.mouse.up();
    await page.waitForTimeout(400);
    ok((await sheet.getAttribute("data-open")) === "true", "swipe up opens a sheet");
    ok((await sheet.getAttribute("aria-label")) === "Start print", `…titled Start print (${await sheet.getAttribute("aria-label")})`);
    const items = (await sheet.locator(".phone-sheet__link").allTextContents()).map((t) => t.trim());
    ok(JSON.stringify(items) === JSON.stringify(["Send a file…", "Models"]), `it offers ${JSON.stringify(items)}`);
    ok(!(await page.getByRole("dialog", { name: /Send/ }).filter({ hasNot: sheet }).count()), "the swipe did not also open Send");
    await page.screenshot({ path: path.join(OUT, "1-start-sheet.png") });
    await sheet.getByRole("link", { name: "Models" }).click();
    await page.waitForURL(/\/models/, { timeout: 10000 });
    ok(true, "Models opens the Models page");
    await page.waitForTimeout(500);
    ok((await sheet.getAttribute("data-open")) === "false", "and the sheet closes");

    // More: no Models any more.
    await bar.getByRole("button", { name: "More" }).click();
    await page.waitForTimeout(400);
    const more = (await sheet.locator(".phone-sheet__link").allTextContents()).map((t) => t.trim());
    ok(!more.includes("Models") && more.includes("Projects"), `More lists ${JSON.stringify(more)}`);
    await page.screenshot({ path: path.join(OUT, "2-more.png") });
    await page.keyboard.press("Escape");
    await page.waitForTimeout(300);

    // A plain tap still opens Send.
    await start.click();
    await page.waitForTimeout(800);
    ok((await page.locator(".sd, [role='dialog'][aria-label*='Send']").count()) > 0, "a tap on Start print still opens Send");
    await page.screenshot({ path: path.join(OUT, "3-tap.png") });
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
