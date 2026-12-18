// Headless check that the Models page never runs wider than the window (the desktop app
// at about 2576 px wide clipped the top-bar label and the "More" buttons). Writes
// $OUT/models-wide-<w>.png for each width.
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=… node scripts/models-wide-check.cjs
const fs = require("fs");
const os = require("os");
const path = require("path");

function loadPlaywright() {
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
(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const pw = loadPlaywright();
  // ENGINE=webkit is closest to the desktop app on Linux (WebKitGTK).
  const browser = await pw[process.env.ENGINE || "chromium"].launch();
  for (const width of [1280, 1920, 2576]) {
    const c = await browser.newContext({ viewport: { width, height: 1150 } });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
    const page = await c.newPage();
    await page.goto(`${BASE}/models`, { waitUntil: "domcontentloaded" });
    await page.locator(".mdl-usage").waitFor({ timeout: 20000 });
    await page.waitForTimeout(2500);
    await page.screenshot({ path: path.join(OUT, `models-wide-${width}.png`) });
    const m = await page.evaluate(() => {
      const r = (sel) => document.querySelector(sel)?.getBoundingClientRect();
      const usage = document.querySelector(".mdl-usage");
      const more = [...document.querySelectorAll("button, a")].filter((b) => /^More/.test(b.textContent?.trim() ?? ""));
      return {
        vw: document.documentElement.clientWidth,
        usageRight: r(".mdl-usage")?.right ?? 0,
        usageClipped: usage ? usage.scrollWidth > usage.clientWidth : false,
        moreRight: Math.max(0, ...more.map((b) => b.getBoundingClientRect().right)),
      };
    });
    const ok = m.usageRight <= m.vw && m.moreRight <= m.vw;
    console.log(`${ok ? "PASS" : "FAIL"}  ${width}px: label ends ${Math.round(m.usageRight)}, More ends ${Math.round(m.moreRight)}, window ${m.vw}${m.usageClipped ? " (label shortened with …)" : ""}`);
    await c.close();
  }
  await browser.close();
})().catch((e) => {
  console.log(`FAIL  ${e.message}`);
  process.exit(1);
});
