// Every phone detail view closes with a sideways swipe or "back". Runs against the
// server on BASE (default :9090) without restarting it. READ-ONLY.
//   node scripts/phone-swipe-shots.cjs      Output: .dev-logs/phone-swipe/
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
const OUT = path.join(ROOT, ".dev-logs", "phone-swipe");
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
  const swipe = async (y = 420) => {
    await touch("touchStart", 50, y);
    for (let i = 1; i <= 6; i++) await touch("touchMove", 50 + 40 * i, y + i);
    await touch("touchEnd");
    // Short on purpose: one tap right after a swipe has to work.
    await page.waitForTimeout(400);
  };
  const where = () => new URL(page.url()).pathname;
  const open = page.locator(".edge-panel--right[data-open='true']");
  const go = async (to) => {
    await page.goto(`${BASE}${to}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1800);
  };

  // A panel over a list: open its first row, swipe, then again with "back".
  const panel = async (name, to, row, shot) => {
    await go(to);
    const first = page.locator(row).first();
    if (!(await first.isVisible().catch(() => false))) return console.log(`SKIP  ${name}: the list is empty here`);
    for (const how of ["swipe", "back"]) {
      await first.tap();
      await page.waitForTimeout(900);
      if ((await open.count()) !== 1) return ok(false, `${name}: ${how}: opens as a full-screen sheet`);
      if (how === "swipe") {
        if (shot) await page.screenshot({ path: path.join(OUT, shot) });
        await swipe(120);
      } else {
        await page.goBack();
        await page.waitForTimeout(700);
      }
      ok((await open.count()) === 0 && where() === to.split("?")[0], `${name}: ${how} returns to the list`);
    }
  };
  await panel("spool", "/filament", ".fil-main tbody tr, .fil-main li button, .fil-main [role='row']:not(:first-child)", "spool.png");
  await panel("job history", "/jobs?tab=history", ".jh-file__btn", "job.png");
  await panel("service task", "/service", ".svc-sec li button, .svc-sec tbody tr");

  // A detail page: from a scrolled Fleet to a printer and back.
  await go("/fleet");
  await page.locator("#main-content").evaluate((el) => (el.scrollTop = 500));
  await page.waitForTimeout(400);
  const before = await page.locator("#main-content").evaluate((el) => el.scrollTop);
  await page.evaluate(() => {
    const names = [...document.querySelectorAll(".cockpit-pcard__menu")];
    names.find((b) => b.getBoundingClientRect().top > 0).click();
  });
  await page.getByRole("menuitem", { name: /open/i }).first().click();
  await page.waitForTimeout(1800);
  ok(where().startsWith("/printer/"), "printer: opens from Fleet");
  await page.screenshot({ path: path.join(OUT, "printer.png") });
  await swipe(120);
  await page.waitForTimeout(1200);
  const after = await page.locator("#main-content").evaluate((el) => el.scrollTop);
  ok(where() === "/fleet", "printer: swipe returns to Fleet");
  ok(Math.abs(after - before) < 5, `printer: the list is where it was (${before} → ${after})`);

  await go("/settings");
  await page.locator(".set-nav__link").first().tap();
  await page.waitForTimeout(900);
  await swipe(300);
  ok(where() === "/settings", "settings section: swipe returns to the list");

  await go("/projects");
  const project = page.locator(".prj-card a, a.prj-card, .prj-card__name").first();
  if (await project.isVisible().catch(() => false)) {
    await project.tap();
    await page.waitForTimeout(1500);
    await swipe(120);
    ok(where() === "/projects", "project: swipe returns to the list");
  } else console.log("SKIP  project: the list is empty here");

  await go("/fleet");
  await page.locator(".topbar__btn--attention").tap();
  await page.waitForTimeout(800);
  await swipe(500);
  ok((await page.locator(".attn-pop__inner").count()) === 0, "attention: swipe closes the sheet");

  // A viewer over a file closes first; the file stays.
  await go("/library");
  const file = page.getByText(/\.gcode$/i).first();
  for (let i = 0; i < 3 && !(await file.isVisible().catch(() => false)); i++) {
    await page.getByText("Foreman samples").first().dblclick();
    await page.waitForTimeout(1200);
  }
  await file.tap();
  await page.waitForTimeout(900);
  const viewer = page.locator(".mv");
  for (const how of ["swipe", "back"]) {
    await page.getByRole("button", { name: "G-code view" }).tap();
    await page.waitForTimeout(1500);
    if (how === "swipe") await swipe(30);
    else {
      // A marker entry fires no load event, so don't wait for a navigation.
      await page.evaluate(() => history.back());
      await page.waitForTimeout(900);
    }
    ok((await viewer.count()) === 0 && (await open.count()) === 1, `viewer: ${how} closes it and leaves the file open`);
  }

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
