// Header rules (doc 06 §5b): sub-page titles, search that does something, the
// primary action in the filter row, and that row staying put while the list
// scrolls. Runs against the server on BASE (default :9090). READ-ONLY.
//   node scripts/phone-header-shots.cjs      Output: .dev-logs/phone-header/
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
const OUT = path.join(ROOT, ".dev-logs", "phone-header");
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
  const open = async (viewport, phone) => {
    const c = await browser.newContext({ viewport, deviceScaleFactor: 2, hasTouch: phone, isMobile: phone, serviceWorkers: "block" });
    await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    page.on("pageerror", (e) => errors.push(String(e)));
    return page;
  };
  const go = async (page, to) => {
    await page.goto(`${BASE}${to}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1800);
  };
  // Where the filter row sits against the work area, after scrolling to the end.
  const pinned = (page, selector) =>
    page.evaluate(async (sel) => {
      const work = document.getElementById("main-content");
      const row = work.querySelector(sel);
      if (!row) return { row: false };
      work.scrollTop = 1e6;
      await new Promise((r) => setTimeout(r, 300));
      const a = row.getBoundingClientRect();
      const b = work.getBoundingClientRect();
      const out = { row: true, scrolled: Math.round(work.scrollTop), gap: Math.round(a.top - b.top), width: Math.round(a.width) };
      return out;
    }, selector);

  const phone = await open({ width: 390, height: 844 }, true);
  const title = async () =>
    (await phone.locator(".topbar__ptitle:visible, .topbar__title:visible").first().innerText()).split("\n")[0].trim();

  for (const [to, want] of [["/filament", "Spools"], ["/jobs", "Queue"], ["/projects", "Projects"], ["/service", "Service"], ["/fleet", "Fleet"]]) {
    await go(phone, to);
    const got = await title();
    ok(got === want, `title ${to}: "${got}"`);
  }

  await go(phone, "/filament");
  const rows = () => phone.locator(".fil-tr").count();
  const all = await rows();
  const add = phone.locator(".ui-fbar__primary .ui-page-head__primary");
  ok((await add.count()) === 1 && (await add.innerText()) === "Add spool", "Add spool is in the filter row");
  const box = await add.boundingBox();
  ok(box && box.x + box.width > 360, `…at its right end (${box && Math.round(box.x + box.width)} of 390)`);
  await phone.screenshot({ path: path.join(OUT, "spools.png") });
  await phone.getByRole("button", { name: "Search spools" }).tap();
  const field = phone.locator(".topbar__psearch-input");
  const fb = await field.boundingBox();
  ok(fb && fb.width > 200, `the search field opens (${fb && Math.round(fb.width)} px)`);
  await field.fill("petg");
  await phone.waitForTimeout(400);
  const some = await rows();
  ok(some < all, `typing filters the list (${all} → ${some})`);
  await phone.screenshot({ path: path.join(OUT, "search.png") });
  await field.fill("");
  await phone.getByRole("button", { name: "Close search" }).tap();
  const p = await pinned(phone, ".ui-fbar");
  ok(p.row && p.scrolled > 100 && Math.abs(p.gap) <= 2, `filter row stays while scrolling ${JSON.stringify(p)}`);
  await phone.screenshot({ path: path.join(OUT, "spools-scrolled.png") });
  await phone.getByRole("button", { name: "Filament actions" }).tap();
  await phone.waitForTimeout(500);
  ok((await phone.getByRole("menuitem", { name: "Export spools (CSV)" }).or(phone.getByRole("button", { name: "Export spools (CSV)" })).count()) === 1, "⋯ has real actions");
  await phone.screenshot({ path: path.join(OUT, "more.png") });

  for (const [to, want] of [["/fleet", "Add printer"], ["/jobs", "Add job"], ["/projects", "New project"], ["/service", "New task"]]) {
    await go(phone, to);
    ok((await phone.getByText(want, { exact: true }).count()) >= 1, `${to}: "${want}" is on the page`);
    ok((await phone.locator(".topbar__actions .ui-overflow-btn").count()) === 0, `${to}: no "⋯" in the header`);
    await phone.screenshot({ path: path.join(OUT, `${to.slice(1)}.png`) });
  }

  const desk = await open({ width: 1440, height: 800 }, false);
  await go(desk, "/filament");
  const d = await pinned(desk, ".ui-fbar");
  ok(d.row && d.scrolled > 100 && Math.abs(d.gap) <= 2, `desktop: filter row stays ${JSON.stringify(d)}`);
  ok((await desk.locator(".ui-fbar__primary .ui-page-head__primary").count()) === 1, "desktop: Add spool in the filter row");
  await desk.screenshot({ path: path.join(OUT, "desk-scrolled.png") });

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
