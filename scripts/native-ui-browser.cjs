// Browser (not desktop) native-UI panel check in a headless browser: open Sim's
// Mainsail panel from the printer page, open it again (still one panel), drag it
// by its bar, resize from a corner, double-click to maximize, reload and reopen
// (size remembered), open HellV0 too (one panel each). Looks only; sends no printer
// commands. Screenshots: .dev-logs/native-ui-browser/.
//
//   node scripts/native-ui-browser.cjs          (server running on BASE)
// Env: BASE (default http://127.0.0.1:9090), ENGINE (chromium | webkit).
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
    throw new Error("playwright not found: `npx playwright install chromium` or set PLAYWRIGHT");
  }
}

const ROOT = path.resolve(__dirname, "..");
const BASE = process.env.BASE || "http://127.0.0.1:9090";
const ENGINE = process.env.ENGINE || "chromium";
const OUT = path.join(ROOT, ".dev-logs", "native-ui-browser");
const exe = process.platform === "win32" ? "foreman-server.exe" : "foreman-server";
const token = execFileSync(path.join(ROOT, "target", "debug", exe), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] })
  .toString()
  .trim();
fs.mkdirSync(OUT, { recursive: true });

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};

(async () => {
  const pw = loadPlaywright();
  const browser = await pw[ENGINE].launch();
  const c = await browser.newContext({ viewport: { width: 1600, height: 1000 } });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const printers = await (await page.request.get(`${BASE}/api/printers`)).json();
  const sim = printers.find((x) => x.name === "Sim");
  const hell = printers.find((x) => x.name === "HellV0");
  const bambu = printers.find((x) => x.firmware === "bambu");

  const panels = () => page.locator("section.native-ui--panel");
  const box = async (sel = "section.native-ui--panel") => page.locator(sel).first().boundingBox();
  const openFrom = async (id) => {
    await page.goto(`${BASE}/printer/${id}`, { waitUntil: "domcontentloaded" });
    await page.getByRole("button", { name: /^Open (Mainsail|Fluidd)$/ }).first().click({ timeout: 10000 });
  };

  // Capability gating on the printer page.
  await page.goto(`${BASE}/printer/${bambu.id}`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2000);
  ok((await page.getByRole("button", { name: /^Open (Mainsail|Fluidd)$/ }).count()) === 0, `${bambu.name} (Bambu): no web UI button`);

  await openFrom(sim.id);
  await page.waitForSelector("section.native-ui--panel iframe", { timeout: 10000 });
  ok((await panels().count()) === 1, "Sim: one panel opens");
  ok((await page.locator("section.native-ui--panel iframe").getAttribute("src")) === sim.native_ui.url, `iframe loads ${sim.native_ui.url}`);
  ok(/Sim/.test(await page.locator(".native-ui__bar").first().textContent()), "bar shows the printer name");
  await page.waitForTimeout(3000);
  const frame = page.frames().find((f) => f.url().startsWith(sim.native_ui.url));
  const isMainsail = frame && (await frame.evaluate(() => !!document.querySelector("#app") && /mainsail/i.test(document.head.innerHTML)));
  ok(!!isMainsail, "Mainsail loaded inside the panel");
  await page.screenshot({ path: path.join(OUT, "1-open.png") });

  await page.getByRole("button", { name: "Open Mainsail" }).first().click();
  ok((await panels().count()) === 1, "opening again keeps one panel");

  const b0 = await box();
  const bar = await box(".native-ui__bar");
  await page.mouse.move(bar.x + 200, bar.y + 20);
  await page.mouse.down();
  await page.mouse.move(bar.x + 100, bar.y + 120, { steps: 10 });
  await page.mouse.up();
  const b1 = await box();
  ok(Math.round(b1.x - b0.x) === -100 && Math.round(b1.y - b0.y) === 100, `drag by the bar moves it (-100,+100): ${Math.round(b1.x - b0.x)},${Math.round(b1.y - b0.y)}`);

  const se = await box(".native-ui__edge--se");
  await page.mouse.move(se.x + se.width / 2, se.y + se.height / 2);
  await page.mouse.down();
  await page.mouse.move(se.x + se.width / 2 - 150, se.y + se.height / 2 - 80, { steps: 10 });
  await page.mouse.up();
  const b2 = await box();
  ok(Math.round(b1.width - b2.width) === 150 && Math.round(b1.height - b2.height) === 80, `corner resize (-150,-80): ${Math.round(b2.width - b1.width)},${Math.round(b2.height - b1.height)}`);
  await page.screenshot({ path: path.join(OUT, "2-moved-resized.png") });

  await page.locator(".native-ui__spacer").first().dblclick();
  const b3 = await box();
  ok((await page.locator("section.native-ui--max").count()) === 1 && b3.width > 1500, `double-click the bar maximizes (${Math.round(b3.width)}x${Math.round(b3.height)})`);
  await page.screenshot({ path: path.join(OUT, "3-maximized.png") });
  await page.locator(".native-ui__spacer").first().dblclick();
  const b4 = await box();
  ok(Math.round(b4.width) === Math.round(b2.width) && Math.round(b4.x) === Math.round(b2.x), "double-click again restores the size and place");

  await page.reload({ waitUntil: "domcontentloaded" });
  await openFrom(sim.id);
  await page.waitForSelector("section.native-ui--panel");
  const b5 = await box();
  ok(Math.round(b5.x) === Math.round(b4.x) && Math.round(b5.width) === Math.round(b4.width), "size and place remembered after reload");

  // Another printer (in-app navigation, Sim's panel stays): its own panel, in front.
  await page.evaluate((id) => {
    history.pushState({}, "", `/printer/${id}`);
    dispatchEvent(new PopStateEvent("popstate"));
  }, hell.id);
  await page.waitForTimeout(2500);
  await page.locator(".printer-header").getByRole("button", { name: "Open Mainsail" }).click();
  await page.waitForTimeout(1500);
  ok((await panels().count()) === 2, "HellV0 gets its own panel next to Sim's");
  const front = await page.evaluate(() =>
    [...document.querySelectorAll("section.native-ui--panel")].sort((a, b) => Number(b.style.zIndex) - Number(a.style.zIndex))[0]?.getAttribute("aria-label"),
  );
  ok(/HellV0/.test(front ?? ""), `newest panel in front (${front})`);
  await page.screenshot({ path: path.join(OUT, "4-two-panels.png") });

  for (const [name, left] of [["HellV0", 1], ["Sim", 0]]) {
    await page.locator(`section.native-ui--panel[aria-label^='${name} ']`).locator("button[aria-label^='Close']").click();
    ok((await panels().count()) === left, `close ${name}'s panel (${left} left)`);
  }

  await browser.close();
  console.log(failed ? `${failed} failed` : "all passed");
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
