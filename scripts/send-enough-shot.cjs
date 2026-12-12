// Headless shot of the Send dialog with a spool that might not hold enough (run by
// scripts/e2e-usage-sim.sh enough, against its scratch server). Never presses Print.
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

const { BASE, TOKEN, FILE, OUT } = process.env;

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1500, height: 950 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  await page.goto(`${BASE}/start`, { waitUntil: "domcontentloaded" });
  const dialog = page.getByRole("dialog");
  await dialog.getByText(FILE).first().click({ timeout: 15000 });
  await page.waitForTimeout(2000);
  const text = await dialog.innerText();
  await page.screenshot({ path: OUT });
  const ok = /might not be enough/i.test(text);
  console.log(`${ok ? "PASS" : "FAIL"}  send-dialog        ${ok ? "shows the warning" : text.replace(/\s+/g, " ").slice(0, 500)}`);
  await browser.close();
  process.exit(ok ? 0 : 1);
})().catch((e) => {
  console.log(`FAIL  send-dialog        ${String(e).split("\n")[0]}`);
  process.exit(1);
});
