// Settings → Printers → MK4-emu: the PrusaLink login form, in a headless browser.
// Run by scripts/prusalink-settings-check.sh (scratch server, MK4-emu added with its
// password). Env: BASE, TOKEN, PRINTER_ID, OUT; the real password on stdin.
// Checks: password field empty with a masked hint; Test login with the saved login,
// a wrong typed password, the right typed password; save keeps the password masked.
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

const { BASE, TOKEN, PRINTER_ID, OUT } = process.env;
const PASSWORD = fs.readFileSync(0, "utf8");
fs.mkdirSync(OUT, { recursive: true });
let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1400, height: 1000 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  await page.goto(`${BASE}/settings/printers`, { waitUntil: "domcontentloaded" });
  await page.getByRole("button", { name: "Configure" }).first().click({ timeout: 15000 });

  const pw = page.getByLabel("Password", { exact: true });
  const user = page.getByLabel("User", { exact: true });
  const status = page.locator('[role="status"]').filter({ hasText: /Login|login|PrusaLink|refused|HTTP/ });
  const test = async () => {
    await page.getByRole("button", { name: "Test login" }).click();
    await page.getByRole("button", { name: "Testing…" }).waitFor({ timeout: 2000 }).catch(() => {});
    await page.getByRole("button", { name: "Test login" }).waitFor({ timeout: 30000 });
    await status.first().waitFor({ timeout: 30000 });
    return (await status.first().textContent()) || "";
  };

  ok((await pw.inputValue()) === "", "password field starts empty");
  const hint = (await pw.getAttribute("placeholder")) || "";
  ok(/^saved \(••••..\)/.test(hint) && !hint.includes(PASSWORD), `masked hint: "${hint}"`);
  ok((await user.inputValue()) === "maker", "user is the saved one (maker)");
  ok(!(await page.content()).includes(PASSWORD), "the page holds no full password");
  await page.screenshot({ path: path.join(OUT, "1-form.png"), fullPage: true });

  let t = await test();
  ok(/Login works \(saved login\)/.test(t), `Test with nothing typed: "${t}"`);

  await pw.fill("wrong-password-123");
  t = await test();
  ok(!/Login works/.test(t), `Test with a wrong typed password fails: "${t}"`);
  await page.screenshot({ path: path.join(OUT, "2-wrong.png"), fullPage: true });

  await pw.fill(PASSWORD);
  t = await test();
  ok(/Login works \(user \+ password\)/.test(t), `Test with the typed password: "${t}"`);

  await page.getByRole("button", { name: "Save changes" }).click();
  await page.getByText("Saved", { exact: true }).waitFor({ timeout: 15000 });
  ok((await pw.inputValue()) === "", "after save the field is empty again");
  const after = await (await page.request.get(`${BASE}/api/printers`)).json();
  const me = after.find((p) => String(p.id) === PRINTER_ID);
  ok(me && /^••••..$/.test(me.access_code || "") && me.username === "maker", `stored, shown masked: ${me && me.access_code}`);
  t = await test();
  ok(/Login works \(saved login\)/.test(t), `Test after save, nothing typed: "${t}"`);
  await page.screenshot({ path: path.join(OUT, "3-saved.png"), fullPage: true });

  await browser.close();
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL ${e.message.split("\n")[0]}`);
  process.exit(1);
});
