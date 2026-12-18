// Headless check of the Slicer's filament remap (on the hand-test server,
// scripts/try-branch-server.sh): a multi-colour 3MF whose PETG isn't loaded on the
// printer is flagged "No PETG loaded", Slice is held back, "Remap or load…" offers the
// loaded slots (nearest colour, material change marked) and loading a spool, which asks
// "Is it loaded in …?" before it assigns. The printer's slots, the spool list and the
// load call are faked in the browser: no printer and no inventory is touched.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/filament-remap FILE=119 PRINTER=4 \
//     node scripts/filament-remap-ui-check.cjs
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
const FILE = Number(process.env.FILE ?? 119);
const PRINTER = Number(process.env.PRINTER ?? 4);
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

const spool = (id, name, material, color) => ({
  id, filament_id: id, name, vendor: "Test", material, modifier: null, abrasive: false, color_hex: color,
  multi_color_hexes: [], multi_color_direction: null, remaining_weight: 800, initial_weight: 1000, used_weight: 200,
  spool_weight: null, location: null, lot_nr: null, price: null, diameter: 1.75, density: 1.24, extruder_temp: null,
  bed_temp: null, first_used: null, last_used: null, registered: "2026-01-01T00:00:00Z", archived: false, comment: null,
});
const slot = (tool, s, write = "now") => ({
  printer_id: PRINTER, printer_name: "bambu", tool, label: `AMS 1 · slot ${tool + 1}`, spool_id: s?.id ?? null, spool: s,
  tray: s ? { slot: tool, color: s.color_hex, material: s.material, remaining: null } : null,
  writable: true, read_only_reason: null, printer_write: write,
});
// The A1 as it was: four PLA, no PETG.
let slots = [
  slot(0, spool(901, "Blue PLA", "PLA", "0A2CA0")),
  slot(1, spool(902, "White PLA", "PLA", "FFFFFF")),
  slot(2, spool(903, "Red PLA", "PLA", "C12E1F")),
  slot(3, spool(904, "Black PLA", "PLA", "000000")),
];
const petg = spool(905, "White PETG", "PETG", "F5F5F5");
let loadCall = null;

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const json = (route, body) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  await page.route(`**/api/printers/${PRINTER}/spools`, (r) => json(r, slots));
  await page.route(`**/api/printers/${PRINTER}/spools/candidates*`, (r) =>
    json(r, [petg, ...slots.map((s) => s.spool)].map((s) => ({ spool: s, loaded: [], warnings: [], blocked: false }))),
  );
  await page.route(`**/api/printers/${PRINTER}/spools/load`, async (r) => {
    loadCall = JSON.parse(r.request().postData() ?? "{}");
    const at = slots.findIndex((s) => s.tool === loadCall.tool);
    slots = slots.map((s, i) => (i === at ? slot(s.tool, petg) : s));
    json(r, { slot: slots[at], warnings: [], overridden: false, unloaded_from: [], printer_write: "written" });
  });
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const sliceBtn = page.getByRole("button", { name: "Slice", exact: true }).first();
    await sliceBtn.waitFor({ timeout: 20000 });
    await sliceBtn.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    // Pick the faked printer if another is chosen.
    const fils = dlg.getByRole("list", { name: "The file's filaments" }).locator("li");
    await fils.first().waitFor({ timeout: 30000 });
    await page.waitForTimeout(1500);
    const missing = dlg.locator(".slx-projfils__missing");
    ok((await missing.count()) === 1, `one filament flagged as not loaded (${await missing.count()})`);
    ok(((await missing.first().textContent()) ?? "").includes("No PETG loaded"), "it is the PETG");
    const go = dlg.locator("footer").getByRole("button", { name: "Slice", exact: true });
    ok(!(await go.isEnabled()), "Slice waits for the remap");
    const status = (await dlg.locator("footer").textContent()) ?? "";
    ok(/Filament 2 \(PETG\) isn't loaded/.test(status), "the status says which filament");
    const tabs = dlg.getByRole("group", { name: "Plates in the file" }).getByRole("button");
    const flags = async () => (await tabs.evaluateAll((bs) => bs.map((b) => b.getAttribute("data-check")))).join(",");
    ok((await flags()) === "ok,ok,missing,missing,ok,ok,ok", `plates 3 and 4 need the PETG (${await flags()})`);
    await page.screenshot({ path: path.join(OUT, "1-missing.png") });

    await missing.getByRole("button", { name: "Remap or load…" }).click();
    const panel = page.getByRole("dialog", { name: /Remap Filament 2/ });
    await panel.waitFor({ timeout: 5000 });
    const opts = panel.getByRole("list", { name: "Loaded slots" }).getByRole("button");
    ok((await opts.count()) === 4, "every loaded slot is offered");
    const first = (await opts.first().textContent()) ?? "";
    ok(first.includes("White PLA") && first.includes("PETG → PLA"), `nearest colour first, material change marked ("${first}")`);
    await page.screenshot({ path: path.join(OUT, "2-remap.png") });

    // Load it: pick slot 2, the PETG spool, confirm it's loaded.
    await panel.getByLabel("Slot to load").click();
    await page.getByRole("option", { name: /^AMS 1 · slot 2/ }).click();
    await panel.getByLabel("Spool to load").waitFor({ timeout: 5000 });
    await panel.getByLabel("Spool to load").click();
    const petgOpts = page.getByRole("option", { name: /PETG/ });
    ok((await page.getByRole("option", { name: /PLA/ }).count()) === 0, "only PETG spools are offered to load");
    await petgOpts.first().click();
    const ask = panel.getByRole("group", { name: "Confirm it is loaded" });
    await ask.waitFor({ timeout: 5000 });
    const q = (await ask.textContent()) ?? "";
    ok(/Is #905 White PETG loaded in AMS 1 · slot 2\?/.test(q), "asks whether the spool is loaded in that slot");
    ok(/sets AMS 1 · slot 2 on bambu to PETG/.test(q), "says what the printer slot becomes");
    ok(loadCall === null, "nothing is assigned before the confirm");
    await page.screenshot({ path: path.join(OUT, "3-confirm.png") });
    await ask.getByRole("button", { name: "Yes, it's loaded" }).click();
    await panel.waitFor({ state: "detached", timeout: 5000 });
    ok(loadCall?.tool === 1 && loadCall?.spool_id === 905 && loadCall?.confirm_write === true, `assigned with the confirmed write (${JSON.stringify(loadCall)})`);
    await page.waitForTimeout(1000);
    ok((await missing.count()) === 0, "nothing flagged any more");
    const row = (await fils.nth(1).textContent()) ?? "";
    ok(row.includes("White PETG"), `filament 2 now prints from the PETG ("${row.replace(/\s+/g, " ").slice(0, 60)}")`);
    ok(await go.isEnabled(), "Slice is ready");
    ok((await flags()) === "ok,ok,mixed,mixed,ok,ok,ok", `plates 3 and 4 now mix PETG and PLA (${await flags()})`);
    await page.screenshot({ path: path.join(OUT, "4-loaded.png") });
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
