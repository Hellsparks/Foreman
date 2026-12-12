// Installability and update check for the web app, at 390 px (run by scripts/pwa-check.sh).
// Talks only to the scratch server and vite it is given. Output: PASS/FAIL lines and
// .dev-logs/pwa-ui/*.png.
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

const { BASE, DEV, TOKEN, OUT, DIST, RUN } = process.env;
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

/** A real (not incognito) profile: Chrome calls incognito pages not installable. */
async function open(name, base) {
  const { chromium } = loadPlaywright();
  const options = {
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
  };
  const dir = path.join(RUN, `profile-${name}`);
  const ctx = await chromium
    .launchPersistentContext(dir, options)
    .catch(() => chromium.launchPersistentContext(dir, { ...options, executablePath: "/usr/bin/chromium" }));
  await ctx.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
  const page = ctx.pages()[0] ?? (await ctx.newPage());
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto(`${base}/settings`, { waitUntil: "load" });
  await page.waitForSelector(".set-nav", { timeout: 15000 });
  return { ctx, page, errors };
}

async function installable(page, ctx, label) {
  const cdp = await ctx.newCDPSession(page);
  const manifest = await cdp.send("Page.getAppManifest");
  ok(manifest.url.endsWith("/manifest.webmanifest") && manifest.errors.length === 0, `${label}: manifest parses`);
  const { installabilityErrors } = await cdp.send("Page.getInstallabilityErrors");
  const ids = installabilityErrors.map((e) => e.errorId).join(", ");
  ok(installabilityErrors.length === 0, `${label}: installable${ids ? ` (${ids})` : ""}`);
}

/** The item follows the browser's prompt; use a stand-in if this Chromium sent none. */
async function installItem(page, label) {
  const item = page.locator(".pwa-install");
  if (!(await item.count())) {
    await page.evaluate(() => {
      const e = new Event("beforeinstallprompt", { cancelable: true });
      e.prompt = async () => {};
      e.userChoice = Promise.resolve({ outcome: "dismissed" });
      window.dispatchEvent(e);
    });
  }
  await item.waitFor({ timeout: 5000 });
  ok((await item.innerText()).includes("HTTPS or localhost"), `${label}: Settings offers Install, with the HTTPS note`);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  ok(overflow <= 0, `${label}: no horizontal scroll at 390 px`);
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });

  // 1. Vite dev server: manifest and icons, no service worker.
  const dev = await open("dev", DEV);
  await installable(dev.page, dev.ctx, "dev");
  await installItem(dev.page, "dev");
  ok((await dev.page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length)) === 0, "dev: no service worker");
  ok(dev.errors.length === 0, `dev: no page errors ${dev.errors.join("; ")}`);
  await dev.ctx.close();

  // 2. The built app as foreman-server serves it.
  const { ctx, page, errors } = await open("built", BASE);
  await page.evaluate(() => navigator.serviceWorker.ready.then(() => true));
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
  await installable(page, ctx, "built");
  await installItem(page, "built");
  await page.screenshot({ path: path.join(OUT, "settings-install-390.png") });

  await page.evaluate(() => fetch("/api/health").then((r) => r.json()));
  await page.reload({ waitUntil: "load" });
  const cached = await page.evaluate(async () => {
    const urls = [];
    for (const k of await caches.keys()) for (const r of await (await caches.open(k)).keys()) urls.push(new URL(r.url).pathname);
    return urls;
  });
  ok(cached.includes("/index.html") && cached.some((u) => u.endsWith(".js")), `shell cached (${cached.length} files)`);
  ok(!cached.some((u) => /^\/(api|ws|theme|mcp)(\/|$)/.test(u)), "no API, WebSocket or theme response cached");
  ok(!(await page.locator(".ui-toast").count()), "no update toast on a first install");

  await ctx.setOffline(true);
  await page.reload({ waitUntil: "load" });
  ok((await page.locator("#root *").count()) > 0, "offline: the app shell still opens");
  await ctx.setOffline(false);
  await page.reload({ waitUntil: "load" });

  // 3. A new build ships: the toast appears and Reload moves to it.
  const sw = path.join(DIST, "sw.js");
  fs.writeFileSync(sw, fs.readFileSync(sw, "utf8").replace(/const BUILD_ID = "[^"]+"/, 'const BUILD_ID = "next-build"'));
  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration()).update());
  const toast = page.locator(".ui-toast", { hasText: "Update ready" });
  await toast.waitFor({ timeout: 15000 });
  ok(true, "new build: Update ready toast");
  await page.screenshot({ path: path.join(OUT, "update-ready-390.png") });
  const reloaded = page.waitForEvent("load", { timeout: 15000 });
  await toast.getByRole("button", { name: "Reload" }).click();
  await reloaded;
  await page.waitForFunction(async () => (await caches.keys()).join() === "foreman-shell-next-build");
  ok(true, "Reload: the new worker is in charge and the old cache is gone");
  ok(errors.length === 0, `built: no page errors ${errors.join("; ")}`);
  await ctx.close();

  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  ${e.message.split("\n")[0]}`);
  process.exit(1);
});
