// Headless check of multi-plate slicing in the Slicer UI on the hand-test server
// (scripts/try-branch-server.sh): a Library STL with enough copies to spill onto extra
// plates shows "Queue all N plates", "As a project" and "Send plate N…"; Queue all puts
// one item per plate on the queue. Removes the queue items, the saved file (Library
// trash) and the job afterwards. Printers stay untouched (9190 has drivers off).
//
//   BASE=http://127.0.0.1:9190 TOKEN=… OUT=.dev-logs/scratch/multi-plate FILE=62 COPIES=12 \
//     node scripts/multi-plate-ui-check.cjs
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
const FILE = Number(process.env.FILE ?? 62);
const COPIES = Number(process.env.COPIES ?? 12);
let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};
const api = async (method, p, body) => {
  const r = await fetch(`${BASE}${p}`, {
    method,
    headers: { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  return r.headers.get("content-type")?.includes("json") ? r.json() : null;
};

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch();
  const c = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: new URL(BASE).hostname, path: "/" }]);
  const page = await c.newPage();
  let job = null;
  try {
    await page.goto(`${BASE}/library?file=${FILE}`, { waitUntil: "domcontentloaded" });
    const slice = page.getByRole("button", { name: "Slice", exact: true }).first();
    await slice.waitFor({ timeout: 20000 });
    await slice.click();
    const dlg = page.locator('.slx[role="dialog"]');
    await dlg.waitFor({ timeout: 20000 });
    const more = dlg.getByRole("button", { name: "More copies" }).first();
    await more.waitFor({ timeout: 20000 });
    for (let i = 1; i < COPIES; i++) await more.click();
    await page.waitForTimeout(1500);
    await page.screenshot({ path: path.join(OUT, "1-prepare.png") });
    const go = dlg.locator("footer").getByRole("button", { name: "Slice", exact: true });
    await go.waitFor({ timeout: 20000 });
    ok(await go.isEnabled(), "Slice is enabled");
    await go.click();
    const queueAll = dlg.getByRole("button", { name: /^Queue all \d+ plates$/ });
    await queueAll.waitFor({ timeout: 240000 });
    const label = await queueAll.textContent();
    const n = Number(label.match(/\d+/)[0]);
    ok(n > 1, `result offers "${label}"`);
    ok(await dlg.getByRole("button", { name: "As a project" }).isVisible(), '"As a project" shown');
    ok(await dlg.getByRole("button", { name: /^Send plate \d+…$/ }).isVisible(), '"Send plate N…" shown');
    ok(await dlg.getByText(/spread over \d+ plates/).isVisible(), "the spill note is shown");
    await page.screenshot({ path: path.join(OUT, "2-result.png") });
    const footer = dlg.locator("footer");
    const fits = await footer.evaluate((f) => [...f.querySelectorAll(".ui-btn")].every((b) => b.scrollWidth <= b.clientWidth + 1));
    ok(fits, "footer button labels are not cut");
    const queued = new Set(((await api("GET", "/api/queue"))?.lanes ?? []).flatMap((l) => l.items.map((i) => i.item.id)));
    if (await queueAll.isEnabled()) {
      await queueAll.click();
      await page.waitForTimeout(3000);
      await page.screenshot({ path: path.join(OUT, "3-queued.png") });
      const items = ((await api("GET", "/api/queue"))?.lanes ?? [])
        .flatMap((l) => l.items.map((i) => i.item))
        .filter((i) => !queued.has(i.id) && i.source === "slicer");
      const plates = items.map((i) => i.plate).sort((a, b) => a - b);
      ok(items.length === n && plates.every((p, k) => p === k + 1), `${items.length} queue items, plates ${plates.join(",")}`);
      for (const i of items) await api("DELETE", `/api/queue/${i.id}`);
      const files = [...new Set(items.map((i) => i.file_id))];
      if (files.length) await api("POST", "/api/library/trash-many", { ids: files });
      const jobs = await api("GET", "/api/slicing/jobs");
      job = (jobs ?? []).find((j) => j.saved_entry_id != null && files.includes(j.saved_entry_id)) ?? null;
    } else {
      ok(false, "Queue all is disabled (no printer picked?)");
    }
  } catch (e) {
    await page.screenshot({ path: path.join(OUT, "error.png") }).catch(() => {});
    ok(false, `error: ${e.message.split("\n")[0]}`);
  } finally {
    if (job) await api("DELETE", `/api/slicing/jobs/${job.id}`);
    await browser.close();
  }
  console.log(failed ? `RESULT: ${failed} FAILED` : "RESULT: PASS");
  process.exit(failed ? 1 : 0);
})();
