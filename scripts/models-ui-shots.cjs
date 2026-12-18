// Headless shots of the Models section (run by scripts/models-ui-check.sh).
// READ-ONLY against MakerWorld and Printables: browses, searches and opens model pages
// through the scratch server, a few seconds apart. Never presses Import or Sign in.
// Output: $OUT/*.png and PASS/FAIL lines.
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
const shot = (page, name) => page.screenshot({ path: path.join(OUT, `${name}.png`) });

async function context(browser, opts) {
  const c = await browser.newContext(opts);
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
  return c;
}

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const errors = [];

  // ── desktop ────────────────────────────────────────────────────────────────
  const c = await context(browser, { viewport: { width: 1600, height: 1000 } });
  const page = await c.newPage();
  page.on("pageerror", (e) => errors.push(String(e)));

  await page.goto(`${BASE}/`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1500);
  const nav = await page.locator("nav").first().innerText().catch(() => "");
  ok(/Library[\s\S]*Models/.test(nav), "rail lists Models right below Library");

  await page.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
  await page.waitForSelector(".mdl-home-row .mdl-card:not(.mdl-card--ghost)", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(3000);
  const tiles = await page.locator(".mdl-card:not(.mdl-card--ghost)").count();
  ok(tiles >= 5, `MakerWorld home rows show cards (${tiles})`);
  const imgs = await page.locator(".mdl-card__img[src]").count();
  ok(imgs >= 3, `card images load through the proxy (${imgs})`);
  const bar = await page.locator(".mdl-top").boundingBox().catch(() => null);
  ok(bar && bar.height <= 80, `top bar is one row (${bar ? Math.round(bar.height) : "?"} px high)`);
  await shot(page, "01-home-makerworld");

  // Open the first card: inspector with licence, profiles and footer.
  await page.locator(".mdl-card:not(.mdl-card--ghost)").first().click();
  await page.waitForSelector(".mdl-lic", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(2500);
  ok(await page.locator(".mdl-lic").isVisible().catch(() => false), "inspector shows the licence card");
  const profiles = await page.locator(".mdl-variants [role=radio], .mdl-variants input[type=radio]").count();
  ok(profiles >= 1, `inspector lists print profiles (${profiles})`);
  const foot = await page.locator(".mdl-foot").innerText().catch(() => "");
  ok(/Sign in with Bambu|needs a Bambu account/.test(foot), "no account, no default: footer asks to sign in to MakerWorld");
  const box = await page.locator(".mdl-foot").boundingBox().catch(() => null);
  ok(box && box.y + box.height <= 1000, `inspector footer is on screen (bottom ${box ? Math.round(box.y + box.height) : "?"} of 1000)`);
  const thumbs = await page.$$eval(".mdl-thumb img", (els) => els.filter((e) => e.naturalWidth > 0).length).catch(() => 0);
  ok(thumbs >= 2, `gallery thumbnails load (${thumbs})`);
  await shot(page, "02-inspector-makerworld-signin");
  const more = page.locator(".mdl-variant__more").first();
  if (await more.isVisible().catch(() => false)) {
    await more.click();
    await page.waitForTimeout(1500);
    await shot(page, "03-inspector-plates");
  }

  // Search.
  await page.locator(".mdl-search input").fill("cable clip");
  await page.locator(".mdl-search input").press("Enter");
  await page.waitForSelector(".mdl-grid .mdl-card", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(2500);
  const hits = await page.locator(".mdl-grid .mdl-card").count();
  ok(hits >= 5, `search "cable clip" fills the grid (${hits})`);
  await shot(page, "04-search-makerworld");

  // Printables, Both.
  await page.getByRole("button", { name: "Back to home" }).click().catch(() => {});
  await page.locator(".mdl-site", { hasText: "Printables" }).click();
  await page.waitForSelector(".mdl-home-row .mdl-card:not(.mdl-card--ghost)", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(3000);
  ok((await page.locator(".mdl-card:not(.mdl-card--ghost)").count()) >= 5, "Printables home rows show cards");
  await page.locator(".mdl-card:not(.mdl-card--ghost)").first().click();
  await page.waitForSelector(".mdl-lic", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(2500);
  const pfoot = await page.locator(".mdl-foot").innerText().catch(() => "");
  ok(/Open on Printables/.test(pfoot) && /Sign in to Printables/.test(pfoot), "Printables not signed in: Open on Printables + Sign in");
  ok((await page.locator(".mdl-variants input[type=checkbox]").count()) >= 1, "Printables inspector lists files with checkboxes");
  await shot(page, "05-inspector-printables");

  await page.locator(".mdl-site", { hasText: "Both" }).click();
  await page.waitForTimeout(6000);
  await shot(page, "06-home-both");

  // A pasted MakerWorld link opens the model.
  await page.locator(".mdl-site", { hasText: "MakerWorld" }).click();
  await page.waitForTimeout(1500);
  await page.locator(".mdl-search input").fill("https://makerworld.com/en/models/438261");
  await page.locator(".mdl-search input").press("Enter");
  await page.waitForSelector(".mdl-lic", { timeout: 40000 }).catch(() => {});
  await page.waitForTimeout(2500);
  ok(/Opened from a MakerWorld link/.test(await page.locator(".mdl-insp").innerText().catch(() => "")), "a pasted link opens the model with a note");
  await shot(page, "07-pasted-link");

  // Settings.
  await page.goto(`${BASE}/settings/model-sites`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  const ms = await page.locator("main").innerText().catch(() => "");
  ok(/Model sites/.test(ms) && /Printables/.test(ms) && /Bambu/.test(ms), "Settings → Model sites shows Bambu + Printables");
  await shot(page, "08-settings-model-sites");
  await page.goto(`${BASE}/settings/integrations`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  ok(/MakerWorld default account/i.test(await page.locator("main").innerText().catch(() => "")), "Settings → Integrations has the MakerWorld default");
  await page.locator("text=MakerWorld default account").scrollIntoViewIfNeeded().catch(() => {});
  await shot(page, "09-settings-makerworld-default");
  await c.close();

  // ── phone ──────────────────────────────────────────────────────────────────
  const pc = await context(browser, { viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  const phone = await pc.newPage();
  phone.on("pageerror", (e) => errors.push(String(e)));
  await phone.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
  await phone.waitForSelector(".mdl-home-row .mdl-card:not(.mdl-card--ghost)", { timeout: 40000 }).catch(() => {});
  await phone.waitForTimeout(3000);
  ok((await phone.locator(".mdl-card:not(.mdl-card--ghost)").count()) >= 3, "phone: list rows");
  await shot(phone, "10-phone-home");
  await phone.locator(".mdl-card:not(.mdl-card--ghost)").first().click();
  await phone.waitForSelector(".mdl-lic", { timeout: 40000 }).catch(() => {});
  await phone.waitForTimeout(2500);
  ok(await phone.locator(".mdl-foot").isVisible().catch(() => false), "phone: detail has the pinned footer");
  await shot(phone, "11-phone-detail");
  await pc.close();

  ok(errors.length === 0, `no page errors${errors.length ? ": " + errors.slice(0, 3).join(" | ") : ""}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  ${e}`);
  process.exit(1);
});
