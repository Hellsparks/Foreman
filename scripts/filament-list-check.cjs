// Headless check of the Slicer's filament list (on the hand-test server from
// scripts/try-branch-server.sh, started with --fresh so the santa files are there):
//
// 1. Three santas (FILES, 4 filaments each) on the A1 with blue / white / red / black in the
//    AMS and grey outside: ONE list of 4 filaments, each "3 parts"; red prints from the red
//    slot, beige shares white; the legend names each filament once.
// 2. Tap a filament: one picker (slots first, no keyboard), "Swap" with black swaps both.
// 3. "Different filament for this part…" changes one santa only.
// 4. A multi-colour stock spool shows its colours on the chip.
// 5. "As designed" / "As loaded" recolours the view.
// 6. One santa with the AMS loaded the other way round (black in 1, white in 2): white
//    still prints from white, black from black.
// Slots and stock are faked in the browser: nothing reaches a printer. PHONE=1: 360×800.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/fil-list FILES=63,64,65 PRINTER=4 \
//     node scripts/filament-list-check.cjs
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
const FILES = (process.env.FILES ?? "63,64,65").split(",").map(Number);
const PRINTER = Number(process.env.PRINTER ?? 4);
const PHONE = process.env.PHONE === "1";
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

// The A1 as it reports: trays with a material and colour, no spool linked.
const tray = (tool, color, label) => ({
  printer_id: PRINTER, printer_name: "bambu", tool, label: label ?? `AMS 1 · slot ${tool + 1}`, spool_id: null, spool: null,
  tray: { slot: tool, color, material: "PLA", remaining: null }, writable: true, read_only_reason: null, printer_write: "now",
});
const SANTA_AMS = [tray(0, "0A2CA0"), tray(1, "FFFFFF"), tray(2, "C12E1F"), tray(3, "000000"), tray(254, "A0A0A0", "External spool")];
const SWAPPED_AMS = [tray(0, "000000"), tray(1, "FFFFFF")];
const spool = (id, name, color, more = {}) => ({
  spool: {
    id, filament_id: id, name, vendor: "Test", material: "PLA", modifier: null, abrasive: false, color_hex: color,
    multi_color_hexes: [], multi_color_direction: null, remaining_weight: 800, initial_weight: 1000, used_weight: 200,
    spool_weight: null, location: null, lot_nr: null, price: null, diameter: 1.75, density: 1.24, extruder_temp: null,
    bed_temp: null, first_used: null, last_used: null, registered: "2026-01-01T00:00:00Z", archived: false, comment: null, ...more,
  },
  loaded: [],
});
const STOCK = [spool(927, "Blue Green", null, { multi_color_hexes: ["1E5AA8", "2E9E5B"] }), spool(928, "Skin", "F2C9A0")];

async function openSlicer(c, slots, files, tag) {
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const json = (route, body) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  await page.route(`**/api/printers/${PRINTER}/spools`, (r) => json(r, slots));
  await page.route(/\/api\/spools(\?.*)?$/, (r) => json(r, STOCK));
  await page.goto(`${BASE}/library`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(1500);
  await page.evaluate(
    ({ ids, printer }) => window.dispatchEvent(new CustomEvent("foreman:open-slicer", { detail: { libraryIds: ids, printerId: printer } })),
    { ids: files, printer: PRINTER },
  );
  const dlg = page.locator('.slx[role="dialog"]');
  await dlg.waitFor({ timeout: 20000 });
  const list = dlg.getByRole("list", { name: "Filaments" });
  await list.waitFor({ timeout: 30000 });
  await page.waitForTimeout(3000);
  await page.screenshot({ path: path.join(OUT, `${tag}-open.png`) });
  return { page, dlg, list, errors };
}

const rowsOf = async (list) => (await list.locator(":scope > li").allTextContents()).map((t) => t.replace(/\s+/g, " ").trim());

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: PHONE ? { width: 360, height: 800 } : { width: 1440, height: 900 }, hasTouch: PHONE, isMobile: PHONE });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  try {
    // ── 1. three santas: one list ──
    const { page, dlg, list, errors } = await openSlicer(c, SANTA_AMS, FILES, "santas");
    const rows = await rowsOf(list);
    ok(rows.length === 4, `one list of 4 filaments for 3 santas (${rows.length} rows)`);
    ok(rows.every((r) => /3 parts/.test(r)), "each says 3 parts");
    ok(rows.some((r) => /slot 3/.test(r)) && !rows.some((r) => /no close colour/.test(r)), `red prints from the red slot, nothing flagged (${JSON.stringify(rows)})`);
    ok((await dlg.locator(".slx-projfils").count()) === 0, "no per-part filament lists");
    const legend = (await dlg.getByRole("list", { name: "Colours in the 3D view" }).locator("li").allTextContents()).map((t) => t.replace(/\s+/g, " ").trim());
    ok(new Set(legend).size === legend.length && legend.length <= 4, `legend names each filament once (${JSON.stringify(legend)})`);

    // ── 2. one picker, Swap ──
    const whiteRow = list.locator(":scope > li").nth(0);
    const blackRow = list.locator(":scope > li").nth(1);
    const before = [await whiteRow.textContent(), await blackRow.textContent()];
    await whiteRow.locator(".slx-fil").click();
    const picker = page.getByRole("dialog", { name: /print it with/ });
    await picker.waitFor({ timeout: 5000 });
    ok((await picker.getByRole("list", { name: "Loaded slots" }).locator("li").count()) === 5, "the picker shows the 5 loaded slots first");
    ok(await picker.getByRole("searchbox", { name: "Search spools" }).evaluate((el) => el !== document.activeElement), "the search field doesn't pop the keyboard");
    await page.screenshot({ path: path.join(OUT, "picker.png") });
    const blackCell = picker.locator(".slx-ss__slotcell", { hasText: "slot 4" });
    await blackCell.getByRole("button", { name: "Swap" }).click();
    await picker.waitFor({ state: "detached", timeout: 3000 });
    const after = [await whiteRow.textContent(), await blackRow.textContent()];
    ok(/slot 2/.test(before[0]) && /slot 4/.test(before[1]) && /slot 4/.test(after[0]) && /slot 2/.test(after[1]), `Swap: white ↔ black in one tap (${before.map((t) => t.match(/slot \d/)?.[0])} → ${after.map((t) => t.match(/slot \d/)?.[0])})`);
    // Swap back for the rest.
    await whiteRow.locator(".slx-fil").click();
    await picker.locator(".slx-ss__slotcell", { hasText: "slot 2" }).getByRole("button", { name: "Swap" }).click();

    // ── 3. one part only ──
    const part1 = dlg.locator(".slx-part").first();
    await part1.getByRole("button", { name: "Different filament for this part…" }).click();
    const own = part1.getByRole("list", { name: /its own picks/ });
    await own.locator("li").nth(3).locator(".slx-fil").click();
    await picker.waitFor({ timeout: 5000 });
    await picker.locator(".slx-ss__slotcell", { hasText: "slot 1" }).locator(".slx-ss__slot").click();
    await page.waitForTimeout(300);
    ok(/only this part/.test((await own.locator("li").nth(3).textContent()) ?? ""), "the santa's own pick is marked 'only this part'");
    const redRow = (await rowsOf(list)).find((r) => /slot 3/.test(r));
    ok(!!redRow, "the shared red pick is unchanged");
    await part1.getByRole("button", { name: "Done" }).click();

    // ── 4. multi-colour stock spool on the chip ──
    await list.locator(":scope > li").nth(2).locator(".slx-fil").click();
    await picker.waitFor({ timeout: 5000 });
    const search = picker.getByRole("searchbox", { name: "Search spools" });
    await search.click();
    await search.fill("blue green");
    await picker.getByRole("button", { name: /Blue Green/ }).click();
    const sw = list.locator(":scope > li").nth(2).locator(".slx-fil [style]").first();
    const bg = (await sw.count()) ? await sw.evaluate((el) => getComputedStyle(el).backgroundImage + getComputedStyle(el).backgroundColor) : "";
    ok(/gradient|rgb\((?!0, 0, 0\))/.test(bg), `the stock spool's chip shows its colours (${bg.slice(0, 60)})`);

    // ── 5. as designed / as loaded ──
    const canvas = dlg.locator(".slx-canvas canvas");
    await canvas.scrollIntoViewIfNeeded();
    const loaded = await canvas.screenshot();
    await dlg.getByRole("group", { name: "Colours in the view" }).getByRole("button", { name: "As designed" }).click();
    await page.waitForTimeout(500);
    const designed = await canvas.screenshot();
    await page.screenshot({ path: path.join(OUT, "as-designed.png") });
    ok(!loaded.equals(designed), "'As designed' recolours the view");
    await dlg.getByRole("group", { name: "Colours in the view" }).getByRole("button", { name: "As loaded" }).click();
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
    await page.close();

    // ── 6. one santa, AMS loaded the other way round ──
    const s = await openSlicer(c, SWAPPED_AMS, [FILES[0]], "swapped");
    const r6 = await rowsOf(s.list);
    const white = r6.find((r) => /^Filament 1/.test(r)) ?? "";
    const black = r6.find((r) => /^Filament 2/.test(r)) ?? "";
    ok(/slot 2/.test(white) && /slot 1/.test(black), `white prints from white (slot 2), black from black (slot 1) (${JSON.stringify(r6.slice(0, 2))})`);
    ok(s.errors.length === 0, "no page errors (swapped AMS)");
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
