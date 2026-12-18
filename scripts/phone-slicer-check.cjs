// Headless check of the Slicer on a phone (360×800, on the hand-test server from
// scripts/try-branch-server.sh): the Prepare page is one scrolling column (the view
// scrolls away, the setup is open below it), the 3D view draws plate 1 of FILE, "Other
// spool from stock…" opens the spool search with the field focused, and with the
// keyboard up (the viewport shrunk to 360×430) the search sheet still ends above it.
// Printer slots and stock are faked in the browser; nothing reaches a printer.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/phone-slicer FILE=50 PRINTER=4 \
//     node scripts/phone-slicer-check.cjs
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
const FILE = Number(process.env.FILE ?? 50);
const PRINTER = Number(process.env.PRINTER ?? 4);
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

const spool = (id, name, material, color, more = {}) => ({
  id, filament_id: id, name, vendor: "Test", material, modifier: null, abrasive: false, color_hex: color,
  multi_color_hexes: [], multi_color_direction: null, remaining_weight: 800, initial_weight: 1000, used_weight: 200,
  spool_weight: null, location: null, lot_nr: null, price: null, diameter: 1.75, density: 1.24, extruder_temp: null,
  bed_temp: null, first_used: null, last_used: null, registered: "2026-01-01T00:00:00Z", archived: false, comment: null, ...more,
});
const slot = (tool, s) => ({
  printer_id: PRINTER, printer_name: "bambu", tool, label: `AMS 1 · slot ${tool + 1}`, spool_id: s?.id ?? null, spool: s,
  tray: s ? { slot: tool, color: s.color_hex, material: s.material, remaining: null } : null,
  writable: true, read_only_reason: null, printer_write: "now",
});
const slots = [slot(0, spool(901, "Blue PLA", "PLA", "0A2CA0")), slot(1, spool(902, "White PLA", "PLA", "FFFFFF"))];
const stock = [
  spool(911, "Brick Red", "PLA", "B22222"),
  spool(912, "Snow", "PLA", "FAFAFA"),
  spool(913, "Carbon PETG", "PETG-CF", "222222", { abrasive: true }),
  spool(914, "Old", "PLA", "808080", { archived: true }),
].map((s) => ({ spool: s, loaded: [] }));

/** Share of the canvas that isn't the empty bed or background (anything bright or coloured). */
async function drawn(page, canvas) {
  const png = (await canvas.screenshot()).toString("base64");
  return page.evaluate(async (png) => {
    const img = new Image();
    img.src = `data:image/png;base64,${png}`;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.width;
    c.height = img.height;
    const g = c.getContext("2d");
    g.drawImage(img, 0, 0);
    const d = g.getImageData(0, 0, c.width, c.height).data;
    const at = (i) => [d[i], d[i + 1], d[i + 2]];
    // The most common colour is the background or the bed; count pixels far from the two most common.
    const hist = new Map();
    for (let i = 0; i < d.length; i += 16) {
      const k = at(i).map((v) => v >> 4).join(",");
      hist.set(k, (hist.get(k) ?? 0) + 1);
    }
    const top = [...hist].sort((a, b) => b[1] - a[1]).slice(0, 3).map(([k]) => k.split(",").map((v) => Number(v) * 16 + 8));
    let n = 0;
    for (let i = 0; i < d.length; i += 4) {
      const p = at(i);
      if (top.every((t) => Math.abs(t[0] - p[0]) + Math.abs(t[1] - p[1]) + Math.abs(t[2] - p[2]) > 60)) n++;
    }
    return n / (d.length / 4);
  }, png);
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium, devices } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ ...devices["Pixel 5"], viewport: { width: 360, height: 800 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const json = (route, body) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  await page.route(`**/api/printers/${PRINTER}/spools`, (r) => json(r, slots));
  await page.route(/\/api\/spools(\?.*)?$/, (r) => json(r, stock));
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const sliceBtn = page.getByRole("button", { name: "Slice", exact: true }).first();
    await sliceBtn.waitFor({ timeout: 20000 });
    await sliceBtn.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    const canvas = dlg.locator(".slx-canvas canvas");
    await canvas.waitFor({ timeout: 20000 });
    await page.waitForTimeout(4000);
    await page.screenshot({ path: path.join(OUT, "1-prepare.png") });

    // Plate 1 is drawn (not an empty bed).
    const tabs = dlg.getByRole("group", { name: "Plates in the file" });
    const p1 = (await tabs.count()) ? tabs.getByRole("button", { name: /^Plate 1/ }) : null;
    if (p1) await p1.click();
    await page.waitForTimeout(1500);
    const share1 = await drawn(page, canvas);
    ok(share1 > 0.01, `plate 1's model is drawn (${(share1 * 100).toFixed(1)}% of the view)`);
    await page.screenshot({ path: path.join(OUT, "2-plate1.png") });

    // One scrolling column: the view scrolls away and the setup is under it, open.
    const body = dlg.locator(".slx__body");
    const before = await canvas.boundingBox();
    const panel = dlg.getByRole("complementary", { name: "Slicing setup" });
    const pb = await panel.boundingBox();
    ok(pb && before && pb.y >= before.y + before.height - 2, "the setup sits under the 3D view");
    ok((await dlg.locator(".slx-panel__handle").count()) === 0, "no Settings strip to open first");
    await body.evaluate((b) => (b.scrollTop = b.scrollHeight));
    await page.waitForTimeout(300);
    const after = await canvas.boundingBox();
    ok(after && before && after.y < before.y - 100, `the view scrolls away (top ${Math.round(before?.y ?? 0)} → ${Math.round(after?.y ?? 0)})`);
    await page.screenshot({ path: path.join(OUT, "3-scrolled.png") });
    // A touch scroll that starts on the setup scrolls the page (touch-action allows it).
    const ta = await panel.evaluate((el) => getComputedStyle(el).touchAction);
    ok(ta === "auto" || ta.includes("pan-y"), `the setup lets a finger scroll (touch-action ${ta})`);

    // A tap on the filament opens one picker: the slots first, then the spool search.
    await body.evaluate((b) => (b.scrollTop = 0));
    const fil = dlg.locator(".slx-fil").first();
    await fil.scrollIntoViewIfNeeded();
    await fil.click();
    const ss = page.getByRole("dialog", { name: /print it with|Spool from stock/ });
    await ss.waitFor({ timeout: 5000 });
    ok((await ss.getByRole("list", { name: "Loaded slots" }).locator("li").count()) === 2, "the picker offers the loaded slots");
    const search = ss.getByRole("searchbox", { name: "Search spools" });
    await search.click();
    ok(await search.evaluate((el) => el === document.activeElement), "the search field takes focus when tapped");
    await ss.getByRole("list", { name: "Spools" }).locator("li").first().waitFor({ timeout: 5000 });
    const names = (await ss.getByRole("list", { name: "Spools" }).locator("li").allTextContents()).map((t) => t.replace(/\s+/g, " ").trim());
    ok(names.length === 2 && !names.some((n) => /Carbon|Old/.test(n)), `only spools the printer can print, no archived (${JSON.stringify(names)})`);

    // Keyboard up: the visible part shrinks; the sheet ends above it.
    await page.setViewportSize({ width: 360, height: 430 });
    await page.waitForTimeout(500);
    const sb = await ss.boundingBox();
    ok(sb && sb.y >= 0 && sb.y + sb.height <= 431, `the sheet fits above the keyboard (${Math.round(sb?.y ?? 0)}-${Math.round((sb?.y ?? 0) + (sb?.height ?? 0))} of 430)`);
    const fb = await search.boundingBox();
    ok(fb && fb.y >= 0 && fb.y + fb.height <= 430, "the search field is in view");
    await page.screenshot({ path: path.join(OUT, "4-search-keyboard.png") });
    await search.fill("red");
    await ss.getByRole("button", { name: /Brick Red/ }).click();
    await ss.waitFor({ state: "detached", timeout: 3000 });
    ok(/#911 Brick Red/.test((await fil.textContent()) ?? ""), "one tap picks the spool");
    await page.setViewportSize({ width: 360, height: 800 });
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
