// Headless check that the Slicer's 3D view shows each part in the colour of the slot
// its filament is mapped to (on the hand-test server, scripts/try-branch-server.sh): the
// legend names filament → slot, hovering a part says which filament it prints with, and
// remapping a filament to another slot recolours the part at once. The printer's slots
// are faked in the browser (four PLA: blue, white, red, black): no printer is touched.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/part-colours FILE=119 PRINTER=4 \
//     node scripts/part-colours-ui-check.cjs
// MIX=1: plate 1's objects alternate between filaments 1 and 3 instead (two colours on one plate).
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
const slot = (tool, s) => ({
  printer_id: PRINTER, printer_name: "bambu", tool, label: `AMS 1 · slot ${tool + 1}`, spool_id: s?.id ?? null, spool: s,
  tray: s ? { slot: tool, color: s.color_hex, material: s.material, remaining: null } : null,
  writable: true, read_only_reason: null, printer_write: "now",
});
const slots = [
  slot(0, spool(901, "Blue PLA", "PLA", "0A2CA0")),
  slot(1, spool(902, "White PLA", "PLA", "FFFFFF")),
  slot(2, spool(903, "Red PLA", "PLA", "C12E1F")),
  slot(3, spool(904, "Black PLA", "PLA", "000000")),
];

/** Share of the 3D view's pixels that are clearly `hue` ("red" / "blue"), from a screenshot. */
async function share(page, canvas, hue) {
  const png = (await canvas.screenshot()).toString("base64");
  return page.evaluate(
    async ({ png, hue }) => {
      const img = new Image();
      img.src = `data:image/png;base64,${png}`;
      await img.decode();
      const c = document.createElement("canvas");
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext("2d");
      g.drawImage(img, 0, 0);
      const d = g.getImageData(0, 0, c.width, c.height).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) {
        const [r, gr, b] = [d[i], d[i + 1], d[i + 2]];
        if (hue === "red" ? r > 70 && r > gr * 1.8 && r > b * 1.8 : b > 70 && b > r * 1.8 && b > gr * 1.5) n++;
      }
      return n / (d.length / 4);
    },
    { png, hue },
  );
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && console.log(`      (console: ${m.text().slice(0, 200)})`));
  page.on("response", async (r) => {
    if (/\/model$/.test(r.url())) {
      const b = await r.body().catch(() => Buffer.alloc(0));
      console.log(`      (model: ${r.status()} ${b.length} bytes, ${b.subarray(0, 4).toString()})`);
    }
  });
  const json = (route, body) => route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  await page.route(`**/api/printers/${PRINTER}/spools`, (r) => json(r, slots));
  // With MIX=1 the file's plate 1 prints its objects alternately with filaments 1 and 3
  // (the model's header is rewritten in the browser): several colours on one plate.
  if (process.env.MIX === "1") {
    await page.route(`**/api/library/files/${FILE}/model`, async (route) => {
      const res = await route.fetch();
      const b = Buffer.from(await res.body());
      const n = b.readUInt32LE(4);
      const head = JSON.parse(b.subarray(8, 8 + n).toString());
      let k = 0;
      for (const p of head.parts) if (p.plate === 1) p.filaments = p.filaments.map(() => (k++ % 2 ? 3 : 1));
      for (const pl of head.plates) if (pl.index === 1) pl.filaments = [1, 3];
      let h = Buffer.from(JSON.stringify(head));
      while ((8 + h.length) % 4) h = Buffer.concat([h, Buffer.from(" ")]);
      const len = Buffer.alloc(4);
      len.writeUInt32LE(h.length);
      await route.fulfill({ status: 200, contentType: "application/octet-stream", body: Buffer.concat([b.subarray(0, 4), len, h, b.subarray(8 + n)]) });
    });
  }
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const sliceBtn = page.getByRole("button", { name: "Slice", exact: true }).first();
    await sliceBtn.waitFor({ timeout: 20000 });
    await sliceBtn.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    const fils = dlg.getByRole("list", { name: "Filaments" }).locator(":scope > li");
    await fils.first().waitFor({ timeout: 30000 });
    await page.waitForTimeout(2000);
    const legend = dlg.getByRole("list", { name: "Colours in the 3D view" });
    await legend.waitFor({ timeout: 10000 });
    const rows = async () => (await legend.locator("li").allTextContents()).map((t) => t.replace(/\s+/g, " ").trim());
    const first = await rows();
    if (process.env.MIX === "1") {
      ok(
        first.length === 2 && /^Filament 1 PLA.*White PLA/.test(first[0]) && /^Filament 3 PLA.*Red PLA · AMS 1 · slot 3/.test(first[1]),
        `legend lists both filaments of plate 1 (${JSON.stringify(first)})`,
      );
      const canvas = dlg.locator(".slx-canvas canvas");
      const red = await share(page, canvas, "red");
      ok(red > 0.005, `some parts are drawn red (${(red * 100).toFixed(1)}% of the view)`);
      const box = await canvas.boundingBox();
      const seen = new Set();
      for (let y = 0.3; y <= 0.8; y += 0.03) {
        for (let x = 0.25; x <= 0.75; x += 0.03) {
          await page.mouse.move(box.x + box.width * x, box.y + box.height * y);
          await page.waitForTimeout(40);
          const t = dlg.getByRole("tooltip");
          if (await t.count()) seen.add((((await t.textContent()) ?? "").match(/Filament \d/) ?? [""])[0]);
        }
      }
      ok(seen.has("Filament 1") && seen.has("Filament 3"), `hovering finds both filaments (${[...seen].join(", ")})`);
      await page.mouse.move(box.x + 5, box.y + 5);
      await page.screenshot({ path: path.join(OUT, "mix.png") });
      ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
      throw null;
    }
    // Plate 1 prints with filament 1 (grey PLA): nearest loaded colour is the white PLA.
    ok(first.length === 1 && /^Filament 1 PLA/.test(first[0]), `legend lists plate 1's filament (${JSON.stringify(first)})`);
    ok(/White PLA · AMS 1 · slot 2/.test(first[0] ?? ""), "…and the slot it prints from");

    // Hover the parts: the tip names the part, its filament and slot.
    const canvas = dlg.locator(".slx-canvas canvas");
    const box = await canvas.boundingBox();
    let tip = "";
    for (let y = 0.35; y <= 0.75 && !tip; y += 0.05) {
      for (let x = 0.3; x <= 0.7 && !tip; x += 0.05) {
        await page.mouse.move(box.x + box.width * x, box.y + box.height * y);
        await page.waitForTimeout(60);
        const t = dlg.getByRole("tooltip");
        if (await t.count()) tip = ((await t.textContent()) ?? "").trim();
      }
    }
    ok(/Filament 1 PLA → White PLA · AMS 1 · slot 2/.test(tip), `hovering a part says what it prints with ("${tip}")`);
    await page.screenshot({ path: path.join(OUT, "1-white.png") });
    await page.mouse.move(box.x + 5, box.y + 5);
    await page.waitForTimeout(200);
    ok((await dlg.getByRole("tooltip").count()) === 0, "the tip goes away off the parts");
    const redBefore = await share(page, canvas, "red");

    // Remap filament 1 to the red PLA: the parts turn red.
    await fils.nth(0).locator("button.slx-fil").click();
    await page.getByRole("dialog", { name: /print it with/ }).locator(".slx-ss__slot", { hasText: "Red PLA" }).click();
    await page.waitForTimeout(800);
    const after = await rows();
    ok(/Red PLA · AMS 1 · slot 3/.test(after[0] ?? ""), `legend follows the remap (${JSON.stringify(after)})`);
    const redAfter = await share(page, canvas, "red");
    ok(redAfter > 0.02 && redAfter > redBefore * 5, `the parts are drawn red now (${(redBefore * 100).toFixed(1)}% → ${(redAfter * 100).toFixed(1)}% of the view)`);
    await page.screenshot({ path: path.join(OUT, "2-red.png") });

    // Plate 6 prints with filament 4 (black): shown lifted, not lost on the dark bed.
    const tabs = dlg.getByRole("group", { name: "Plates in the file" }).getByRole("button");
    await tabs.nth(5).click();
    await page.waitForTimeout(1500);
    const six = await rows();
    ok(six.length === 1 && /^Filament 4 PLA.*Black PLA · AMS 1 · slot 4/.test(six[0]), `plate 6's legend: its black filament (${JSON.stringify(six)})`);
    await page.screenshot({ path: path.join(OUT, "3-plate6-black.png") });
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    // null: the MIX run ends early on purpose.
    if (e !== null) ok(false, String(e).split("\n")[0]);
    if (e !== null)
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
