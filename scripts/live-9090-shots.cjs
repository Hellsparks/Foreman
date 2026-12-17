// Headless check of the owner's running Foreman (run by scripts/live-9090-check.sh).
// Looks only: it opens pages and menus, never sets a printer up, slices or prints.
// Prints PASS/FAIL lines and writes 1920x1080 screenshots to OUT.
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

const { BASE, TOKEN, OUT, STL } = process.env;
const host = new URL(BASE).hostname;
let fails = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}  ${name.padEnd(34)} ${String(detail).replace(/\s+/g, " ").slice(0, 220)}`);
  if (!ok) fails++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  const c = await browser.newContext({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: 1 });
  await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: host, path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("response", (r) => r.status() >= 500 && errors.push(`${r.status()} ${r.request().method()} ${new URL(r.url()).pathname}`));
  const shot = (name) => page.screenshot({ path: path.join(OUT, `${name}.png`) });
  const openSlicer = async () => {
    await page.goto(`${BASE}/library?file=${STL}`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(1500);
    await page
      .getByRole("button", { name: "Slice", exact: true })
      .first()
      .click({ timeout: 8000 })
      .catch(() => page.evaluate((id) => window.dispatchEvent(new CustomEvent("foreman:open-slicer", { detail: { libraryIds: [id] } })), Number(STL)));
    await page.locator(".slx").waitFor({ timeout: 15000 });
  };

  try {
    // 1. Settings › Slicing: no database errors, every printer row finishes loading.
    await page.goto(`${BASE}/settings/slicing`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(8000);
    const body = await page.locator("body").innerText();
    check("settings: no database error", !/database error|no such table/i.test(body), (body.match(/.*(database error|no such table).*/i) ?? [""])[0]);
    const stuck = (body.match(/Loading…/g) ?? []).length;
    check("settings: rows finished loading", stuck === 0, `${stuck} rows still "Loading…"`);
    await shot("1-settings-slicing");
    for (const name of ["bambu", "HellV0"]) {
      const row = page.locator("details, li, section, div").filter({ has: page.getByText(name, { exact: true }) }).last();
      const head = (await row.innerText().catch(() => "")).split("\n").slice(0, 4).join(" | ");
      check(`settings: ${name} row`, head.length > 0 && !/Loading…|database error/.test(head), head);
    }

    // 2. Slicer with the STL, no printer picked: the part is drawn.
    await openSlicer();
    await page.waitForTimeout(4000);
    // Whatever printer the Slicer opens on (bambu here): qualities listed, its own bed.
    const picked = await page.locator(".slx-printer__btn .slx-printer__name").textContent().catch(() => "");
    const quals = await page.getByLabel("Quality").locator("option").allTextContents().catch(() => []);
    check(`slicer: ${picked} has qualities`, quals.filter(Boolean).length > 0, quals.slice(0, 4).join(" | "));
    await page.waitForFunction(() => /^Bed \d+/.test(document.querySelector(".slx-view")?.innerText ?? ""), null, { timeout: 15000 }).catch(() => {});
    const view = await page.locator(".slx-view").innerText();
    check(`slicer: ${picked} bed shown`, /Bed \d+ × \d+ mm/.test(view), view.split("\n").find((l) => /Bed|Pick a printer/.test(l)));
    const gl = await page.locator(".slx-canvas canvas").count();
    const withPart = await page.locator(".slx-canvas").screenshot();
    await shot("2-slicer-part-no-printer");
    // Take the part away: the picture changes only if it was drawn.
    await page.locator(".slx-part").first().getByRole("button", { name: /Remove/ }).click().catch(() => {});
    await page.waitForTimeout(1500);
    const noPart = await page.locator(".slx-canvas").screenshot();
    check("slicer: mesh drawn on the bed", gl > 0 && !withPart.equals(noPart), `canvas ${gl}, picture changed ${!withPart.equals(noPart)}`);

    // 3. The left panel scrolls and shows a scrollbar.
    await openSlicer();
    await page.waitForTimeout(2000);
    await page.locator(".slx-printer__btn").click();
    await page.waitForTimeout(3000);
    const sc = await page.locator(".slx-panel").evaluate((e) => {
      const before = e.scrollTop;
      e.scrollTop = e.scrollHeight;
      return { sh: e.scrollHeight, ch: e.clientHeight, bar: e.offsetWidth - e.clientWidth, moved: e.scrollTop - before, oy: getComputedStyle(e).overflowY };
    });
    check("slicer: left panel scrolls", sc.sh > sc.ch && sc.moved > 0 && sc.oy === "auto", JSON.stringify(sc));
    check("slicer: scrollbar space shown", sc.bar > 0, `${sc.bar}px`);
    await shot("3-slicer-panel-scrolled");
    await page.locator(".slx-panel").evaluate((e) => (e.scrollTop = 0));

    // 4. Printer list: suggestions load, the links go to Settings and close the Slicer.
    const why = await page.locator(".slx-printer__list").innerText();
    const looking = (why.match(/Looking for a profile…/g) ?? []).length;
    check("slicer: profiles found per printer", looking === 0, `${looking} still looking · ${why.split("\n").slice(0, 8).join(" | ")}`);
    await shot("4-slicer-printer-list");
    // "Choose another…" sits on printers not set up yet; none left is fine.
    const another = page.locator(".slx-printer__list").getByText("Choose another…");
    if (await another.count()) {
      await another.first().click();
      await page.waitForTimeout(1500);
      check("link: Choose another…", /\/settings\/slicing\?printer=\d+/.test(page.url()) && (await page.locator(".slx").count()) === 0, page.url());
      await shot("5-choose-another-opened-settings");
    } else {
      console.log("SKIP  link: Choose another…            every printer is set up, so no such link");
    }
    await openSlicer();
    await page.locator(".slx-printer__btn").click();
    await page.getByText("All slicing profiles in Settings →").click();
    await page.waitForTimeout(1500);
    check("link: All slicing profiles", /\/settings\/slicing$/.test(page.url()) && (await page.locator(".slx").count()) === 0, page.url());

    // 5. Swatches: Make swatch is offered.
    await page.goto(`${BASE}/tools?tab=swatch`, { waitUntil: "domcontentloaded" });
    await page.waitForTimeout(4000);
    const make = await page.getByRole("button", { name: "Make swatch" }).count();
    const edit = await page.getByRole("button", { name: "Edit in Slicer" }).count();
    check("tools swatch: Make swatch + Edit", make > 0 && edit > 0, `Make swatch ${make}, Edit in Slicer ${edit}`);
    await shot("6-tools-swatch");
    await page.goto(`${BASE}/filament`, { waitUntil: "domcontentloaded" });
    await page.getByRole("tab", { name: "Filaments" }).click({ timeout: 10000 });
    await page.waitForTimeout(3000);
    const rowMake = await page.getByRole("button", { name: "Make swatch" }).count();
    check("filament list: Make swatch rows", rowMake > 0, `${rowMake} rows`);
    await shot("7-filament-make-swatch");
  } catch (e) {
    check("script ran to the end", false, e.message);
    await shot("error").catch(() => {});
  }
  check("no server errors or page errors", errors.length === 0, errors.slice(0, 6).join(" ; "));
  await browser.close();
  process.exit(fails ? 1 : 0);
})();
