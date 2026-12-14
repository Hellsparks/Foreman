// Headless shots of the printer's Controls panel (run by scripts/toolhead-check.sh,
// against its scratch server).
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

const { BASE, TOKEN, PRINTER, OUT, TAG } = process.env;

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  let failed = false;
  for (const [size, viewport] of [["desktop", { width: 1400, height: 1000 }], ["phone", { width: 390, height: 844 }]]) {
    const c = await browser.newContext({ viewport, hasTouch: size === "phone" });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    await page.goto(`${BASE}/printer/${PRINTER}`, { waitUntil: "domcontentloaded" });
    if (size === "phone") await page.getByRole("button", { name: "Controls" }).click({ timeout: 15000 });
    const panel = page.getByRole("region", { name: "Toolhead" });
    await panel.getByRole("group", { name: "Toolhead position" }).waitFor({ timeout: 15000 });
    await panel.scrollIntoViewIfNeeded();
    await page.waitForTimeout(800);
    const wide = await panel.evaluate(
      (el) => [el, ...el.querySelectorAll("*")].filter((e) => e.getBoundingClientRect().right > window.innerWidth + 1).length,
    );
    await panel.screenshot({ path: path.join(OUT, `${TAG}-${size}.png`) });
    console.log(`${wide ? "FAIL" : "PASS"}  layout-${TAG}-${size}${wide ? ` ${wide} elements wider than the screen` : ""}`);
    failed ||= wide > 0;
    await c.close();
  }
  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  screenshots ${String(e).split("\n")[0]}`);
  process.exit(1);
});
