// The printer's Files tab on phone, used end to end on the Sim: folder menu,
// "..", open a file, edit without saving, swipe or "back" to close.
// The only write is a new test file, uploaded and deleted again, on Sim only.
//   node scripts/printer-files-shots.cjs      Output: .dev-logs/printer-files/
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
const OUT = path.join(ROOT, ".dev-logs", "printer-files");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();
const TEST = "foreman_ui_test.cfg";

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
  page.on("dialog", (d) => d.accept());
  const cdp = await c.newCDPSession(page);
  const touch = (type, x, y) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: x === undefined ? [] : [{ x, y }] });
  const drag = async (x0, y0, x1, y1) => {
    await touch("touchStart", x0, y0);
    for (let i = 1; i <= 6; i++) await touch("touchMove", x0 + ((x1 - x0) * i) / 6, y0 + ((y1 - y0) * i) / 6);
    await touch("touchEnd");
    await page.waitForTimeout(700);
  };

  const printers = await (await page.request.get(`${BASE}/api/printers`)).json();
  const sim = printers.find((p) => p.name === "Sim");
  if (!sim) throw new Error("no printer called Sim");
  await page.goto(`${BASE}/printer/${sim.id}`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  const box = await page.locator('.phone-nav a[href="/fleet"]').boundingBox();
  await touch("touchStart", box.x + box.width / 2, box.y + box.height / 2);
  await page.waitForTimeout(800);
  await touch("touchEnd");
  await page.waitForTimeout(600);
  await page.locator('.phone-sheet [role="tab"]', { hasText: "Files" }).first().click();
  await page.waitForSelector(".pfm-item", { timeout: 20000 });
  await page.waitForTimeout(800);

  const listTop = (await page.locator(".pfm-list").boundingBox()).y;
  ok(listTop < 250, `the list starts ${Math.round(listTop)} px down`);
  const url = page.url();
  const sheet = page.locator(".edge-panel--full[data-open='true']");
  const item = (name) => page.locator(".pfm-item", { hasText: name }).first();

  await page.locator(".pfm-folder").click();
  const menu = (await page.getByRole("menuitem").allInnerTexts()).join(", ");
  ok(/printer_data/.test(menu) && /gcodes/.test(menu) && /logs/.test(menu), `folder menu: ${menu}`);
  await page.screenshot({ path: path.join(OUT, "folders.png") });
  await page.getByRole("menuitem", { name: "logs" }).click();
  await page.waitForTimeout(1500);
  ok((await page.locator(".pfm-folder").innerText()).startsWith("logs"), "jumps to logs");
  await item("..").click();
  await page.waitForTimeout(1500);
  ok((await page.locator(".pfm-folder").innerText()).startsWith("printer_data"), '".." goes up');
  await page.locator(".pfm-item", { hasText: "config/" }).click();
  await page.waitForTimeout(1500);

  await item("printer.cfg").click();
  await page.waitForSelector(".pfm-editor", { timeout: 20000 });
  await page.waitForTimeout(600);
  const editor = await page.locator(".pfm-editor").boundingBox();
  ok(editor.height > 500, `the editor is ${Math.round(editor.height)} px tall`);
  await page.screenshot({ path: path.join(OUT, "file.png") });
  const save = page.locator(".pfm-save > button", { hasText: "Save" });
  ok(await save.isDisabled(), "Save waits for a change");
  await page.locator(".pfm-editor").press("End");
  await page.locator(".pfm-editor").pressSequentially(" # not saved");
  ok(await save.isEnabled(), "typing enables Save");
  await page.locator(".pfm-save__more").click();
  ok(await page.getByRole("menuitem", { name: /FIRMWARE_RESTART/ }).isVisible(), "▾ holds Save + FIRMWARE_RESTART");
  await page.locator(".pfm-file__name").click();
  await page.locator(".pfm-file__head .pfm-more").first().click();
  const actions = (await page.getByRole("menuitem").allInnerTexts()).join(", ");
  ok(/Download/.test(actions) && /Rename/.test(actions) && /Revert/.test(actions) && /Delete/.test(actions), `file ⋯: ${actions}`);
  await page.locator(".pfm-file__name").click();

  await drag(60, 400, 340, 410);
  ok((await sheet.count()) === 0 && page.url() === url, "a swipe on the text closes the file");
  ok((await item("printer.cfg").innerText()).includes("unsaved"), "the edit is kept and marked");
  await item("printer.cfg").click();
  await page.waitForTimeout(1200);
  ok((await page.locator(".pfm-editor").inputValue()).includes("# not saved"), "and is there again");
  await page.locator(".pfm-file__head .pfm-more").first().click();
  await page.getByRole("menuitem", { name: "Revert" }).click();
  await page.evaluate(() => history.back());
  await page.waitForTimeout(700);
  ok((await sheet.count()) === 0 && page.url() === url, '"back" closes the file');

  await page.locator(".pfm-head input[type=file]").setInputFiles({ name: TEST, mimeType: "text/plain", buffer: Buffer.from("# Foreman UI test\n") });
  await page.waitForTimeout(3000);
  ok((await item(TEST).count()) === 1, "Upload adds the file");
  await item(TEST).click();
  await page.waitForTimeout(1500);
  await page.locator(".pfm-file__head .pfm-more").first().click();
  await page.getByRole("menuitem", { name: "Delete…" }).click();
  await page.waitForTimeout(3000);
  ok((await item(TEST).count()) === 0 && (await sheet.count()) === 0, "Delete removes it and closes the file");

  let listed = 0;
  page.on("request", (r) => {
    if (/\/files\b.*path=/.test(r.url())) listed++;
  });
  await drag(200, 420, 200, 600);
  await page.waitForTimeout(1200);
  ok(listed > 0, "pulling the list down reloads it");

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
