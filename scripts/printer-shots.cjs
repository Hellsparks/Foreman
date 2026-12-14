// The printer page on phone: every tab. Runs against the server on BASE
// (default :9090). READ-ONLY: nothing is printed, uploaded or deleted.
//   node scripts/printer-shots.cjs      Output: .dev-logs/printer/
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
const PRINTER = process.env.PRINTER_NAME || "Sim";
const OUT = path.join(ROOT, ".dev-logs", "printer");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true, serviceWorkers: "block" });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const printers = await (await page.request.get(`${BASE}/api/printers`)).json();
  const printer = printers.find((p) => p.name === PRINTER) || printers[0];
  const cdp = await c.newCDPSession(page);
  // Phone: the printer's tabs are in the sheet behind a long press on Fleet.
  const openSheet = async () => {
    const box = await page.locator('.phone-nav a[href="/fleet"]').boundingBox();
    const at = [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }];
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: at });
    await page.waitForTimeout(800);
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await page.waitForTimeout(600);
  };
  await page.goto(`${BASE}/printer/${printer.id}`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  await openSheet();
  const names = await page.locator('.phone-sheet [role="tab"]').allInnerTexts();
  console.log(printer.name, "tabs:", names.join(", "));
  for (const name of names) {
    await page.goto(`${BASE}/printer/${printer.id}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1500);
    await openSheet();
    await page.locator('.phone-sheet [role="tab"]', { hasText: name }).first().click();
    await page.waitForTimeout(2500);
    await page.screenshot({ path: path.join(OUT, `${name.trim().toLowerCase().replace(/\W+/g, "-")}.png`) });
  }
  console.log("errors:", errors.join("; ") || "none");
  await browser.close();
})();
