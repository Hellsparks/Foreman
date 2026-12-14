// Headless shots of "Connect your slicer" (run by scripts/slicer-connect-check.sh,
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

const { BASE, TOKEN, PRINTER, OUT } = process.env;

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  let failed = false;
  for (const [size, viewport] of [["desktop", { width: 1400, height: 1000 }], ["phone", { width: 390, height: 844 }]]) {
    const c = await browser.newContext({ viewport, hasTouch: size === "phone" });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    for (const [name, url] of [["config", `/printer/${PRINTER}`], ["settings", "/settings/slicers"]]) {
      await page.goto(`${BASE}${url}`, { waitUntil: "domcontentloaded" });
      if (name === "config") {
        // Phone: the printer's tabs are in the sheet behind a long press on Fleet.
        if (size === "phone") {
          await page.waitForTimeout(2000);
          const box = await page.locator('.phone-nav a[href="/fleet"]').boundingBox();
          const touchPoints = [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }];
          const cdp = await c.newCDPSession(page);
          await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints });
          await page.waitForTimeout(800);
          await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
        }
        await page
          .locator(size === "phone" ? '.phone-sheet [role="tab"]' : '[role="tab"]', { hasText: "Config" })
          .first()
          .click({ timeout: 15000 })
          .catch(async (e) => {
            await page.screenshot({ path: path.join(OUT, `no-config-tab-${size}.png`) });
            throw e;
          });
      }
      await page.getByText(/check cube/).first().waitFor({ timeout: 15000 });
      const box = page.locator(".slicer-box").first();
      await box.scrollIntoViewIfNeeded();
      // Anything of the box sticking out of the screen.
      const wide = await page.evaluate(() =>
        [...document.querySelectorAll(".slicer-box, .slicer-box *")].filter(
          (e) => e.getBoundingClientRect().right > window.innerWidth + 1,
        ).length,
      );
      await page.screenshot({ path: path.join(OUT, `${name}-${size}.png`), fullPage: true });
      await box.screenshot({ path: path.join(OUT, `${name}-${size}-box.png`) });
      console.log(`${wide ? "FAIL" : "PASS"}  layout-${name}-${size}${wide ? ` ${wide} elements wider than the screen` : ""}`);
      failed ||= wide > 0;
    }
    await c.close();
  }
  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  screenshots ${String(e).split("\n")[0]}`);
  process.exit(1);
});
