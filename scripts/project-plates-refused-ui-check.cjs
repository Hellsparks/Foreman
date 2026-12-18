// Headless end-to-end check, with the real OrcaSlicer, of a project whose plates mix
// filaments Orca won't print together (on the hand-test server,
// scripts/try-branch-server.sh): the file's PETG filament is printed from a PETG spool
// picked from stock, the plate tabs flag the mixed plates, "All plates" slices the plates
// that work and lists the refused ones with "Slice plate N on its own". The job is
// discarded afterwards; nothing is sent and no printer is touched (9190 has drivers off).
// Takes 10-20 minutes (every plate is sliced twice).
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/plates-refused FILE=119 \
//     MIXED=3,4 SLICED=1,2,5,6,7 node scripts/project-plates-refused-ui-check.cjs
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
const FILE = Number(process.env.FILE ?? 119);
const MIXED = (process.env.MIXED ?? "3,4").split(",").map(Number);
const SLICED = (process.env.SLICED ?? "1,2,5,6,7").split(",").map(Number);
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  let jobId = null;
  page.on("response", async (r) => {
    if (r.request().method() === "POST" && /\/api\/slicing\/jobs$/.test(r.url())) jobId = (await r.json().catch(() => ({}))).id ?? jobId;
  });
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const sliceBtn = page.getByRole("button", { name: "Slice", exact: true }).first();
    await sliceBtn.waitFor({ timeout: 20000 });
    await sliceBtn.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    const fils = dlg.getByRole("list", { name: "The file's filaments" }).locator("li");
    await fils.first().waitFor({ timeout: 30000 });
    await page.waitForTimeout(1500);

    // Filament 2 (PETG): a PETG spool from stock.
    await fils.nth(1).locator("button.slx-fil").click();
    await fils.nth(1).getByRole("button", { name: "Other spool from stock…" }).click();
    const picker = fils.nth(1).getByText(/Pick a spool|Loading spools/).first();
    await picker.waitFor({ timeout: 10000 });
    await fils.nth(1).getByText("Pick a spool").first().waitFor({ timeout: 20000 });
    await fils.nth(1).getByText("Pick a spool").first().click();
    await page.getByRole("combobox", { name: /Search filaments/ }).fill("PETG");
    const opt = page.getByRole("listbox", { name: "Filaments" }).getByRole("option").first();
    await opt.waitFor({ timeout: 10000 });
    const optText = ((await opt.textContent()) ?? "").replace(/\s+/g, " ").trim();
    await opt.click();
    ok(/PETG/i.test(optText), `filament 2 prints from a PETG spool ("${optText.slice(0, 50)}")`);
    await page.waitForTimeout(800);

    const tabs = dlg.getByRole("group", { name: "Plates in the file" }).getByRole("button");
    for (const n of MIXED) ok((await tabs.nth(n - 1).getAttribute("data-check")) === "mixed", `plate ${n} is flagged as mixing materials`);
    for (const n of SLICED) ok((await tabs.nth(n - 1).getAttribute("data-check")) === "ok", `plate ${n} is fine`);
    await tabs.nth(MIXED[0] - 1).click();
    const note = (await dlg.locator(".slx-plates__name").textContent()) ?? "";
    ok(/PETG \+ PLA: OrcaSlicer may refuse this mix/.test(note), `the plate says why ("${note.slice(0, 90)}")`);
    await page.screenshot({ path: path.join(OUT, "1-prepare.png") });

    const go = dlg.locator("footer").getByRole("button", { name: "Slice", exact: true });
    ok(await go.isEnabled(), "Slice is enabled");
    await go.click();
    const banner = dlg.getByRole("region", { name: "Plates not sliced" });
    await banner.waitFor({ timeout: 25 * 60 * 1000 });
    const text = ((await banner.textContent()) ?? "").replace(/\s+/g, " ");
    ok(text.includes(`Plates ${MIXED.join(", ")} weren't sliced`), `the refused plates are listed ("${text.slice(0, 80)}")`);
    ok(/won't print their filaments together/.test(text), "with the reason in plain words");
    for (const n of MIXED) ok(await banner.getByRole("button", { name: `Slice plate ${n} on its own` }).isVisible(), `"Slice plate ${n} on its own" offered`);
    const res = dlg.getByRole("group", { name: "Plates" }).getByRole("button");
    const got = (await res.allTextContents()).map((t) => Number(t.replace(/\D/g, "")));
    ok(JSON.stringify(got) === JSON.stringify(SLICED), `result has plates ${SLICED.join(", ")} (${got.join(", ")})`);
    await page.screenshot({ path: path.join(OUT, "2-result.png") });

    await banner.getByRole("button", { name: `Slice plate ${MIXED[0]} on its own` }).click();
    await page.waitForTimeout(800);
    const pick = await dlg.getByLabel("Plates to slice").textContent();
    ok(new RegExp(`Plate ${MIXED[0]} only`).test(pick ?? ""), `back in Prepare with plate ${MIXED[0]} picked`);
    ok(errors.length === 0, `no page errors${errors.length ? `: ${errors[0]}` : ""}`);
  } catch (e) {
    ok(false, String(e).split("\n")[0]);
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
  }
  if (jobId) {
    await fetch(`${BASE}/api/slicing/jobs/${jobId}`, { method: "DELETE", headers: { Authorization: `Bearer ${TOKEN}` } }).catch(() => {});
  }
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})();
