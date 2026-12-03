// Terminal growth check: open a printer's Terminal tab and sample the terminal's
// height for 6 s. Fails if it changes by more than TOLERANCE px after the first
// second (the page must not grow by itself), or if shrinking the window doesn't
// refit it. Types nothing into the shell. Runs 1920x1080 and 390x844.
//
//   bash scripts/ui-shoot.sh scripts/terminal-growth.cjs
//
// Env: BASE (set by ui-shoot.sh), PRINTER (name, default HellV0),
//      ENGINE (chromium | webkit, default chromium; webkit ≈ the Linux desktop app's WebKitGTK),
//      PLAYWRIGHT (path to the playwright package if `require("playwright")` fails).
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
    throw new Error("playwright not found: `npx playwright install chromium` or set PLAYWRIGHT");
  }
}

const ROOT = path.resolve(__dirname, "..");
const BASE = process.env.BASE || "http://127.0.0.1:9090";
const PRINTER = process.env.PRINTER || "HellV0";
const ENGINE = process.env.ENGINE || "chromium";
const OUT = path.join(ROOT, ".dev-logs", "terminal-growth");
const TOLERANCE = 4;
const SAMPLES_MS = [1000, 2000, 3000, 4000, 5000, 6000];
const exe = process.platform === "win32" ? "foreman-server.exe" : "foreman-server";
const token = execFileSync(path.join(ROOT, "target", "debug", exe), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] })
  .toString()
  .trim();
fs.mkdirSync(OUT, { recursive: true });

const measure = (page) =>
  page.evaluate(() => {
    const h = (sel) => {
      const el = document.querySelector(sel);
      return el ? Math.round(el.getBoundingClientRect().height) : null;
    };
    const work = document.querySelector(".shell__work");
    const label = [...document.querySelectorAll(".pf-term__label")].map((e) => e.textContent).join("");
    const size = /xterm (\d+)×(\d+)/.exec(label);
    return {
      term: h(".printer-fill:not([hidden]) .pf-term"),
      xterm: h(".printer-fill:not([hidden]) .pf-xterm"),
      fill: h(".printer-fill:not([hidden])"),
      page: h(".printer-page"),
      workScroll: work ? work.scrollHeight : null,
      rows: size ? Number(size[2]) : null,
    };
  });

async function check(pw, vp) {
  const browser = await pw[ENGINE].launch();
  const c = await browser.newContext({ viewport: { width: vp.w, height: vp.h }, isMobile: !!vp.mobile && ENGINE === "chromium", hasTouch: !!vp.mobile });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const printers = await (await page.request.get(`${BASE}/api/printers`)).json();
  const p = printers.find((x) => x.name === PRINTER);
  if (!p) throw new Error(`no printer named ${PRINTER}`);
  await page.goto(`${BASE}/printer/${p.id}`, { waitUntil: "domcontentloaded" });
  await page.waitForSelector('[role="tab"]', { state: "attached", timeout: 10000 });
  // On phone the tabs live in the closed left panel: click through the DOM.
  const opened = await page.evaluate(() => {
    const t = [...document.querySelectorAll('[role="tab"]')].find((b) => b.textContent.trim() === "Terminal");
    if (!t) return false;
    t.click();
    return true;
  });
  if (!opened) throw new Error(`${PRINTER} has no Terminal tab`);
  const start = Date.now();
  const samples = [];
  for (const at of SAMPLES_MS) {
    await page.waitForTimeout(Math.max(0, start + at - Date.now()));
    samples.push({ t: at / 1000, ...(await measure(page)) });
  }
  const tag = `${ENGINE}_${vp.w}x${vp.h}`;
  await page.screenshot({ path: path.join(OUT, `${tag}.png`) });
  // A real resize must still refit (debounced): shrink the window by 200 px.
  await page.setViewportSize({ width: vp.w, height: vp.h - 200 });
  await page.waitForTimeout(800);
  const shrunk = await measure(page);
  await browser.close();

  const terms = samples.map((s) => s.term ?? 0);
  const drift = Math.max(...terms) - Math.min(...terms);
  const last = samples[samples.length - 1];
  const refits = shrunk.rows != null && last.rows != null && shrunk.rows < last.rows;
  const ok = terms[0] > 0 && drift <= TOLERANCE && refits;
  console.log(`\n${tag} (${PRINTER})`);
  console.log("  t(s)  term  xterm  fill   page  workScroll rows");
  for (const s of samples) {
    console.log(`  ${String(s.t).padEnd(5)} ${String(s.term).padEnd(5)} ${String(s.xterm).padEnd(6)} ${String(s.fill).padEnd(6)} ${String(s.page).padEnd(5)} ${String(s.workScroll).padEnd(10)} ${s.rows}`);
  }
  console.log(`  window -200 px: term ${shrunk.term} px, ${last.rows} -> ${shrunk.rows} rows (${refits ? "refits" : "NO REFIT"})`);
  console.log(`  ${ok ? "PASS" : "FAIL"}: terminal height drift after 1 s = ${drift} px (limit ${TOLERANCE})`);
  return ok;
}

(async () => {
  const pw = loadPlaywright();
  let ok = true;
  for (const vp of [
    { w: 1920, h: 1080 },
    { w: 390, h: 844, mobile: true },
  ]) {
    ok = (await check(pw, vp)) && ok;
  }
  process.exit(ok ? 0 : 1);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
