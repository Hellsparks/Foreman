// Headless checks and shots of the failure statistics (run by scripts/failure-shots.sh).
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
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const open = async (viewport) => {
    const c = await browser.newContext({ viewport, deviceScaleFactor: 2 });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    page.on("pageerror", (e) => ok(false, `page error: ${e}`));
    return page;
  };
  const stats = async (page) => {
    await page.goto(`${BASE}/jobs?tab=stats`, { waitUntil: "domcontentloaded" });
    await page.getByRole("heading", { name: /Failure rate/ }).waitFor({ timeout: 10000 });
    await page.waitForTimeout(1000);
  };
  const wide = (page) => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);

  const desk = await open({ width: 1400, height: 1400 });
  await stats(desk);
  const text = await desk.locator("main").first().innerText();
  ok(/Top reasons:/.test(text), "stats name the top reasons per printer");
  ok(/failures by material/i.test(text) && /PETG/.test(text), "stats show failures by material");
  ok((await desk.locator(".jh-trend").count()) === 2, "one trend per printer");
  await desk.screenshot({ path: path.join(OUT, "failures-desk.png") });

  // Marking a failed job's category in History.
  await desk.goto(`${BASE}/jobs?tab=history`, { waitUntil: "domcontentloaded" });
  await desk.getByRole("button", { name: "demo-7.gcode" }).click();
  await desk.getByRole("group", { name: "Failure reason" }).getByRole("button", { name: "Warping" }).click();
  await desk.waitForTimeout(1000);
  ok(await desk.getByRole("row", { name: /demo-7\.gcode.*Warping/ }).isVisible(), "a picked reason shows in History");

  const phone = await open({ width: 390, height: 1900 });
  await stats(phone);
  ok((await wide(phone)) <= 0, "phone: no sideways scroll on Jobs → Stats");
  await phone.screenshot({ path: path.join(OUT, "failures-phone.png") });

  await phone.goto(`${BASE}/printer/1`, { waitUntil: "domcontentloaded" });
  await phone.getByRole("button", { name: "Open Printer sections" }).click();
  await phone.getByRole("tab", { name: "History" }).click();
  await phone.getByRole("button", { name: "Stats", exact: true }).click();
  await phone.getByRole("heading", { name: /Failure rate/ }).waitFor({ timeout: 10000 });
  await phone.waitForTimeout(800);
  ok((await phone.locator(".jh-trend").count()) === 1, "printer page: its own failure stats only");
  ok((await wide(phone)) <= 0, "phone: no sideways scroll on the printer page");
  await phone.screenshot({ path: path.join(OUT, "failures-printer-phone.png") });

  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL  ${e}`);
  process.exit(1);
});
