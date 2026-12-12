// Headless check of the Wrayth theme: bundled fonts load, headings use Chakra Petch, the page is
// dark-only and the mode toggle says so.   bash scripts/ui-shoot.sh scripts/theme-shots.cjs
// READ-ONLY. Output: .dev-logs/theme-ui/*.png and PASS/FAIL lines.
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
const OUT = path.join(ROOT, ".dev-logs", "theme-ui");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();
const theme = fs.readFileSync(path.join(ROOT, "frontend", "public", "themes", "wrayth.json"), "utf8");

let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1500, height: 950 } });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  await c.addInitScript(([t]) => {
    localStorage.setItem("fw-mode", "light"); // the owner chose light; Wrayth must still show dark
    localStorage.setItem("fw-user-theme", t);
  }, [theme]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  await page.goto(`${BASE}/settings/appearance`, { waitUntil: "networkidle" });
  await page.waitForTimeout(1200);
  ok((await page.evaluate(() => document.documentElement.getAttribute("data-fw-mode"))) === "dark", "page is dark although the stored choice is light");
  ok(/This theme is dark only/.test(await page.locator("body").innerText()), "the mode toggle says 'This theme is dark only'");
  ok(await page.getByRole("button", { name: "light mode" }).isDisabled(), "the light button is disabled");

  const fonts = await page.evaluate(async () => {
    await document.fonts.ready;
    const loaded = [...document.fonts].filter((f) => f.status === "loaded").map((f) => `${f.family} ${f.weight}`);
    const h = document.querySelector("h1, h2");
    return { loaded, heading: h ? getComputedStyle(h).fontFamily : null, body: getComputedStyle(document.body).fontFamily };
  });
  console.log("fonts:", JSON.stringify(fonts));
  ok(fonts.loaded.some((f) => f.includes("Chakra Petch")), "Chakra Petch (bundled) loaded");
  ok(fonts.loaded.some((f) => f.includes("JetBrains Mono")), "JetBrains Mono (bundled) loaded");
  ok(/Chakra Petch/.test(fonts.heading || ""), `headings use Chakra Petch (${fonts.heading})`);
  ok(/JetBrains Mono/.test(fonts.body || ""), `body uses JetBrains Mono (${fonts.body})`);
  await page.screenshot({ path: path.join(OUT, "wrayth-appearance.png") });

  await page.goto(`${BASE}/filament`, { waitUntil: "networkidle" });
  await page.waitForTimeout(800);
  await page.screenshot({ path: path.join(OUT, "wrayth-filament.png") });
  await page.goto(`${BASE}/settings/about`, { waitUntil: "networkidle" });
  await page.waitForTimeout(800);
  const about = await page.locator("body").innerText();
  ok(/JetBrains Mono/.test(about) && /Chakra Petch/.test(about) && /OFL-1\.1/.test(about), "About lists both bundled fonts with their OFL-1.1 licence");
  await page.screenshot({ path: path.join(OUT, "wrayth-about.png") });

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
