// Headless: the Send card of one Library file on the owner's running Foreman (run by
// scripts/live-9090-send.sh). Reads the rows; with RESLICE=<printer> it presses
// "Re-slice for <printer>", slices in the Slicer and saves the result to the Library.
// Never presses Print, Queue or Send.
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

const { BASE, TOKEN, OUT, FILE, RESLICE, NOSPOOL } = process.env;
let fails = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}  ${name.padEnd(38)} ${String(detail).replace(/\s+/g, " ").slice(0, 220)}`);
  if (!ok) fails++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  const c = await browser.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1 });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("response", (r) => r.status() >= 500 && errors.push(`${r.status()} ${new URL(r.url()).pathname}`));
  const shot = (n) => page.screenshot({ path: path.join(OUT, `${n}.png`) });
  const row = (name) => page.locator(".sd-row").filter({ has: page.locator(".sd-row__name", { hasText: new RegExp(`^${name}$`) }) });
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(2000);
    await page.getByRole("button", { name: /^Send/ }).filter({ hasNot: page.locator("svg + span:text('Send')") }).last().click({ timeout: 10000 });
    await page.locator(".sd-row").first().waitFor({ timeout: 20000 });
    await page.waitForTimeout(2000);
    await shot("send-card");
    for (const r of await page.locator(".sd-row").all()) {
      const name = await r.locator(".sd-row__name").textContent();
      const btns = (await r.locator("button").allTextContents()).map((t) => t.trim()).filter(Boolean);
      console.log(`      ${name}: ${(await r.locator(".sd-row__reason").first().textContent()) ?? ""} [${btns.join(", ")}]`);
    }
    for (const p of (NOSPOOL ?? "").split(",").filter(Boolean)) {
      const t = await row(p).innerText();
      check(`${p}: no Print without a spool`, !/Print without a spool/.test(t), t.split("\n").slice(0, 3).join(" | "));
      check(`${p}: asks for the swatch's spool`, /Load #\d+/.test(t), t.split("\n").slice(0, 3).join(" | "));
    }
    if (RESLICE) {
      const btn = row(RESLICE).getByRole("button", { name: `Re-slice for ${RESLICE}` });
      check(`${RESLICE}: Re-slice button`, (await btn.count()) === 1);
      await btn.click();
      await page.locator(".slx").waitFor({ timeout: 15000 });
      await page.waitForFunction((p) => document.querySelector(".slx-printer__btn .slx-printer__name")?.textContent === p, RESLICE, { timeout: 20000 });
      check(`slicer opens on ${RESLICE}`, true);
      const slice = page.locator(".slx__foot").getByRole("button", { name: "Slice" });
      await page.waitForFunction(() => !document.querySelector(".slx__foot .ui-btn--primary")?.disabled, null, { timeout: 60000 });
      await shot("reslice-prepare");
      await slice.click();
      await page.getByRole("button", { name: "Save", exact: true }).waitFor({ timeout: 240000 });
      await page.waitForTimeout(2000);
      await shot("reslice-result");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await page.getByRole("button", { name: "Saved", exact: true }).waitFor({ timeout: 60000 });
      const status = await page.locator(".slx-status").textContent().catch(() => "");
      check("saved to the Library", true, status);
    }
  } catch (e) {
    check("script ran to the end", false, e.message);
    await shot("send-error").catch(() => {});
  }
  check("no server errors or page errors", errors.length === 0, errors.slice(0, 5).join(" ; "));
  await browser.close();
  process.exit(fails ? 1 : 0);
})();
