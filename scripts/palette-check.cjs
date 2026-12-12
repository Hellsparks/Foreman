// Command palette check in a headless browser, with real key presses:
// Ctrl+K opens it, typing searches, ↓/Enter open a result, Escape closes and
// focus returns, typing in the top-bar field carries over, actions run, recent
// items appear, and on a phone-width screen it fills the screen. Read-only: it
// never uses "Mark … done". Screenshots: .dev-logs/palette-check/.
//
//   node scripts/palette-check.cjs        (dev server on 9090; vite on BASE)
// Env: BASE (default http://localhost:5173), ENGINE (chromium | webkit).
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
const BASE = process.env.BASE || "http://localhost:5173";
const ENGINE = process.env.ENGINE || "chromium";
const OUT = path.join(ROOT, ".dev-logs", "palette-check");
const exe = process.platform === "win32" ? "foreman-server.exe" : "foreman-server";
const token = execFileSync(path.join(ROOT, "target", "debug", exe), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] })
  .toString()
  .trim();
fs.mkdirSync(OUT, { recursive: true });

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};

(async () => {
  const pw = loadPlaywright();
  const browser = await pw[ENGINE].launch();
  const host = new URL(BASE).hostname;
  const ctx = async (viewport) => {
    const c = await browser.newContext({ viewport });
    await c.addCookies([{ name: "foreman_session", value: token, domain: host, path: "/" }]);
    return c.newPage();
  };
  const dlg = (page) => page.locator("dialog.cmdk");
  const isOpen = (page) => dlg(page).evaluate((d) => d.open);
  const options = (page) => page.locator("dialog.cmdk [role=option] .cmdk__opt-title").allTextContents();
  // Debounce + request: wait until the status line no longer says "Searching…".
  const settle = async (page) => {
    await page.waitForTimeout(200);
    await page
      .waitForFunction(() => !/Searching/.test(document.querySelector(".cmdk__status")?.textContent ?? ""), null, { timeout: 8000 })
      .catch(() => {});
  };

  // ── Desktop ──────────────────────────────────────────────────────────────
  const page = await ctx({ width: 1600, height: 1000 });
  await page.goto(`${BASE}/fleet`, { waitUntil: "networkidle" });

  await page.keyboard.press("Control+k");
  ok(await isOpen(page), "Ctrl+K opens the palette");
  ok(await page.evaluate(() => document.activeElement?.classList.contains("cmdk__input")), "focus is in the palette field");
  ok((await page.locator(".cmdk__group-k").allTextContents()).includes("Actions"), "empty field shows actions");

  await page.keyboard.type("hell");
  await settle(page);
  const hits = await options(page);
  ok(hits.includes("HellV0"), `"hell" finds the printer (${hits.slice(0, 4).join(", ")})`);
  await page.screenshot({ path: path.join(OUT, "1-desktop-results.png") });
  const first = await page.locator("dialog.cmdk [aria-selected=true] .cmdk__opt-title").textContent();
  ok(first === "HellV0", `first result is active (${first})`);
  await page.keyboard.press("Enter");
  await page.waitForURL(/\/printer\/\d+$/, { timeout: 5000 }).catch(() => {});
  ok(/\/printer\/\d+$/.test(page.url()), `Enter opens the printer page (${page.url()})`);
  ok(!(await isOpen(page)), "the palette closes after Enter");

  // Typing in the top-bar field carries over; Escape closes and returns focus.
  await page.waitForLoadState("networkidle");
  await page.locator(".topbar__search-input").click();
  ok(await isOpen(page), "a click on the top-bar field opens the palette");
  await page.keyboard.press("Escape");
  await page.locator(".topbar__search-input").focus();
  await page.keyboard.type("s");
  ok(await isOpen(page), "typing in the top-bar field opens the palette");
  ok((await page.locator(".cmdk__input").inputValue()) === "s", "the typed character carries over");
  await page.keyboard.type("pool");
  await page.keyboard.press("Escape");
  ok(!(await isOpen(page)), "Escape closes the palette");
  ok(await page.evaluate(() => document.activeElement?.classList.contains("topbar__search-input")), "focus returns to the top-bar field");

  // ↓ moves; an action runs.
  await page.keyboard.press("Control+k");
  await page.keyboard.type("add spool");
  await settle(page);
  const acts = await options(page);
  ok(acts[0] === "Add spool", `"add spool" puts the action first (${acts.slice(0, 3).join(", ")})`);
  await page.keyboard.press("Enter");
  await page.waitForTimeout(1500);
  ok(page.url().endsWith("/filament"), `Add spool opens the Filament page (${page.url()})`);
  const newPanel = await page.locator("#inspector-body, .inspector").first().textContent().catch(() => "");
  ok(/spool/i.test(newPanel ?? ""), "the new-spool panel is open");
  await page.screenshot({ path: path.join(OUT, "2-desktop-add-spool.png") });

  // Recent items.
  await page.keyboard.press("Control+k");
  await settle(page);
  const groups = await page.locator(".cmdk__group-k").allTextContents();
  const recent = await page.locator("dialog.cmdk [role=group][aria-label=Recent] .cmdk__opt-title").allTextContents();
  ok(groups[0] === "Recent" && recent[0] === "Add spool" && recent.includes("HellV0"), `recent items, newest first (${recent.join(", ")})`);
  await page.keyboard.press("ArrowDown");
  const second = await page.locator("dialog.cmdk [aria-selected=true] .cmdk__opt-title").textContent();
  ok(second === recent[1], `↓ moves to the next option (${second})`);
  await page.keyboard.press("Escape");

  // Nothing found.
  await page.keyboard.press("Control+k");
  await page.keyboard.type("zzqqxxnothing");
  await settle(page);
  const st = await page.locator(".cmdk__status").textContent();
  ok(/Nothing matches/.test(st), `no match says so (${st})`);
  await page.keyboard.press("Escape");

  // ── Phone ────────────────────────────────────────────────────────────────
  // Tools: no page header buttons, so the global search icon shows (pages
  // with their own header search replace it, Shell.css).
  const phone = await ctx({ width: 390, height: 844 });
  await phone.goto(`${BASE}/tools`, { waitUntil: "networkidle" });
  await phone.getByRole("button", { name: "Search", exact: true }).click();
  ok(await isOpen(phone), "phone: the search icon opens the palette");
  const box = await dlg(phone).boundingBox();
  ok(!!box && Math.round(box.width) === 390 && Math.round(box.height) === 844, `phone: palette fills the screen (${box && `${Math.round(box.width)}×${Math.round(box.height)}`})`);
  await phone.keyboard.type("hell");
  await settle(phone);
  ok((await options(phone)).includes("HellV0"), "phone: search works");
  await phone.screenshot({ path: path.join(OUT, "3-phone.png") });

  await browser.close();
  console.log(failed ? `${failed} FAILED` : "all passed");
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL ${e.message}`);
  process.exit(1);
});
