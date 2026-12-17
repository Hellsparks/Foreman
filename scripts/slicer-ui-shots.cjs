// Headless run of the slicer popup (run by scripts/slicer-ui-check.sh against its
// scratch server): Prepare with All settings open, Slicing, Result, at 1920x1080
// and 390x844. Prints PASS/FAIL lines; exits 1 on any FAIL.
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

const { BASE, TOKEN, IDS, OUT } = process.env;
const ids = IDS.split(",").map(Number);
let fails = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}  ${name.padEnd(30)} ${detail}`);
  if (!ok) fails++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  for (const [size, viewport] of [
    ["1920", { width: 1920, height: 1080 }],
    ["390", { width: 390, height: 844 }],
  ]) {
    const phone = size === "390";
    const c = await browser.newContext({ viewport, hasTouch: phone, deviceScaleFactor: 1 });
    await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
    const page = await c.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("response", (r) => r.status() >= 400 && r.status() !== 401 && errors.push(`${r.status()} ${r.request().method()} ${new URL(r.url()).pathname}`));
    page.on("console", (m) => m.type() === "error" && !/WebGL|GPU|favicon|401|Missing feature|Failed to load resource|dropping to SBC quality/.test(m.text()) && errors.push(m.text()));
    const shot = (name) => page.screenshot({ path: path.join(OUT, `${name}-${size}.png`) });
    const wide = () =>
      page.evaluate(() => [...document.querySelectorAll(".slx *")].filter((e) => !e.closest(".slx-tools") && e.getBoundingClientRect().right > window.innerWidth + 1 && e.offsetParent).length);
    try {
      // The Library's "Slice" button.
      await page.goto(`${BASE}/library?file=${ids[0]}`, { waitUntil: "domcontentloaded" });
      await page.getByText("bracket.stl").first().waitFor({ timeout: 15000 });
      await page.waitForTimeout(800);
      const slice = page.getByRole("button", { name: "Slice", exact: true }).first();
      await slice.click({ timeout: 10000 }).catch(async () => {
        // The phone inspector keeps it in a sheet; open the slicer the same way the app does.
        await page.evaluate((libraryIds) => window.dispatchEvent(new CustomEvent("foreman:open-slicer", { detail: { libraryIds } })), [ids[0]]);
      });
      await page.locator(".slx").waitFor({ timeout: 15000 });
      check(`${size} popup opens`, true);
      // Nobody set a printer up: the A1 is set up from its serial number on its own.
      const printerName = page.locator(".slx-printer__btn .slx-printer__name");
      await page.waitForFunction(() => document.querySelector(".slx-printer__btn .slx-printer__name")?.textContent === "A1 (made up)", null, { timeout: 20000 });
      check(`${size} A1 set up on its own`, true);
      if (!phone) {
        // HellV0 (Klipper) gets Voron 0.1 suggested, one click.
        if (!(await page.locator(".slx-printer__menu").count())) await page.locator(".slx-printer__btn").click();
        const row = page.locator(".slx-printer__list li", { hasText: "HellV0" });
        const why = await row.locator(".slx-printer__why").textContent({ timeout: 10000 });
        check(`${size} HellV0 suggestion`, /Voron 0\.1 0\.4 nozzle.*its name/.test(why ?? ""), why);
        // The list pushes the parts down: nothing covers "Add from Library".
        const menu = await page.locator(".slx-printer__menu").boundingBox();
        const add = await page.locator(".slx-add").boundingBox();
        check(`${size} list does not cover parts`, !!menu && !!add && add.y >= menu.y + menu.height);
        await shot("setup");
        await row.getByRole("button", { name: "Use it" }).click();
        await page.waitForFunction(() => document.querySelector(".slx-printer__btn .slx-printer__name")?.textContent === "HellV0", null, { timeout: 15000 });
        check(`${size} HellV0 set up and picked`, (await printerName.textContent()) === "HellV0");
        // Outside click closes the list; back to the A1 for the slice.
        await page.locator(".slx-printer__btn").click();
        await page.locator(".slx-sec__head").first().click();
        check(`${size} list closes on outside click`, (await page.locator(".slx-printer__menu").count()) === 0);
        await page.locator(".slx-printer__btn").click();
        await page.locator(".slx-printer__opt", { hasText: "A1 (made up)" }).click();
        await page.waitForFunction(() => document.querySelector(".slx-printer__btn .slx-printer__name")?.textContent === "A1 (made up)");
      }
      // A second part, from the Library list in the panel.
      await page.getByRole("button", { name: "+ Add from Library" }).click();
      await page.locator(".slx-add__list").getByText("Models", { exact: false }).first().click().catch(() => {});
      await page.locator(".slx-add__list").getByText("cube.stl").click({ timeout: 10000 });
      await page.locator(".slx-part").nth(1).waitFor();
      check(`${size} two parts`, (await page.locator(".slx-part").count()) === 2);
      // Copies, supports on the plate only, one more wall.
      await page.locator(".slx-part").nth(1).getByRole("button", { name: "More copies" }).click();
      await page.getByRole("radio", { name: "Touching build plate only" }).click({ timeout: 20000 });
      await page.getByRole("radio", { name: "Tree" }).click();
      await page.getByRole("tab", { name: /^Strength/ }).click();
      await page.getByRole("button", { name: "More walls" }).click();
      const summary = await page.locator(".slx-summary").textContent();
      check(`${size} summary`, /Tree supports \(plate only\) · 3 walls/.test(summary ?? ""), summary);
      const slice2 = page.locator(".slx__foot").getByRole("button", { name: "Slice" });
      await page.waitForFunction(() => !document.querySelector(".slx__foot .ui-btn--primary")?.disabled, null, { timeout: 30000 });
      const status = await page.locator(".slx-status").textContent();
      check(`${size} ready to slice`, /3 settings changed/.test(status ?? "") || /settings changed/.test(status ?? ""), status);
      // All settings.
      await page.getByRole("button", { name: /^All settings/ }).click();
      await page.locator(".slx-all").waitFor();
      await page.getByRole("checkbox", { name: "Changed only" }).check();
      await page.waitForTimeout(300);
      const changedRows = await page.locator(".slx-all .slx-row").count();
      await page.getByRole("checkbox", { name: "Changed only" }).uncheck();
      await page.getByRole("searchbox", { name: "Search settings" }).fill("ironing");
      await page.waitForTimeout(300);
      check(`${size} all settings`, changedRows >= 1 && (await page.locator(".slx-all .slx-row").count()) > 0, `changed rows ${changedRows}`);
      if (!phone) await page.waitForTimeout(1500);
      await shot("prepare");
      check(`${size} prepare fits the width`, (await wide()) === 0);
      await page.getByRole("button", { name: "Close all settings" }).click();
      // Slice.
      await slice2.click();
      await page.locator(".slx-progress").waitFor({ timeout: 20000 });
      const step = await page.locator(".slx-progress__step").textContent({ timeout: 500 }).catch(() => "(already done)");
      await shot("slicing");
      check(`${size} slicing shows progress`, true, step);
      await page.locator('.slx[data-stage="result"]').waitFor({ timeout: 240000 });
      await page.waitForTimeout(phone ? 2500 : 4000);
      if (phone) await page.getByRole("button", { name: /Settings/ }).click().catch(() => {});
      await page.waitForTimeout(300);
      await shot("result");
      const facts = await page.locator(".slx-facts").textContent();
      check(`${size} result facts`, /Time/.test(facts ?? "") && /g/.test(facts ?? ""), facts);
      const changes = await page.locator('[aria-label="Changed from the preset"]').textContent();
      check(`${size} result lists changes`, /Wall loops: 3 \(preset 2\)/.test(changes ?? ""), changes);
      check(`${size} result fits the width`, (await wide()) === 0);
      // Back to edit keeps the setup.
      await page.getByRole("button", { name: "← Back to edit" }).click();
      await page.locator('.slx[data-stage="prepare"]').waitFor();
      check(`${size} back keeps parts`, (await page.locator(".slx-part").count()) === 2);
      if (!phone) {
        // Slice again, then Send: the slice is saved, the Slicer closes, and the
        // Send card is on top and takes clicks (it opened under the Slicer before).
        await slice2.click();
        await page.locator('.slx[data-stage="result"]').waitFor({ timeout: 240000 });
        await page.locator(".slx__foot").getByRole("button", { name: /^Send/ }).click();
        await page.locator(".slx").waitFor({ state: "detached", timeout: 20000 });
        const dlg = page.locator('.sd[role="dialog"]');
        await dlg.waitFor({ timeout: 15000 });
        await dlg.locator(".sd-row").first().waitFor({ timeout: 15000 });
        const onTop = await page.evaluate(() => {
          const b = document.querySelector('.sd[role="dialog"] .sd-linkbtn');
          if (!b) return "no button";
          const r = b.getBoundingClientRect();
          const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
          return hit && b.contains(hit) ? "ok" : `covered by ${hit?.className}`;
        });
        await shot("send");
        check(`${size} Send card on top, clickable`, onTop === "ok", onTop);
        // The A1's slice is never offered to HellV0 (Klipper), not even queued.
        const v0 = dlg.locator(".sd-row", { hasText: "HellV0" });
        const v0verdict = await v0.getAttribute("data-verdict");
        const v0buttons = await v0.locator(".sd-row__actions button").allTextContents();
        check(
          `${size} other printer blocked`,
          v0verdict === "gcode" && v0buttons.join("|") === "Re-slice for HellV0",
          `${v0verdict} [${v0buttons.join("|")}]: ${await v0.locator(".sd-row__reason").textContent()}`,
        );
        const facts = await dlg.locator(".sd-facts__list").textContent();
        check(`${size} Send knows the printer`, /A1 \(made up\) · Bambu Lab A1 0\.4 nozzle/.test(facts ?? ""), facts);
        await page.keyboard.press("Escape");
        await dlg.waitFor({ state: "detached", timeout: 5000 });
        check(`${size} closes`, true);
        // Settings › Slicing: one collapsed row per printer; opens on click.
        await page.goto(`${BASE}/settings/slicing`, { waitUntil: "domcontentloaded" });
        const rows = page.locator(".ss-printer");
        await rows.first().waitFor({ timeout: 15000 });
        await page.waitForFunction(() => [...document.querySelectorAll(".ss-printer__sum")].every((e) => e.textContent !== "Loading…"), null, { timeout: 15000 });
        const collapsed = (await page.locator(".ss-printer__body").count()) === 0;
        const toggle = rows.first().locator(".ss-printer__toggle");
        await toggle.click();
        const expanded = (await toggle.getAttribute("aria-expanded")) === "true" && (await page.locator(".ss-printer__body").count()) === 1;
        await page.waitForTimeout(500);
        await shot("settings-slicing");
        check(`${size} Settings rows collapse`, collapsed && expanded, `${await rows.count()} rows`);
      } else {
        // Closing asks nothing in Prepare; the result left behind is discarded on the next slice only.
        await page.locator(".slx__head .slx-close").click();
        await page.locator(".slx").waitFor({ state: "detached" });
        check(`${size} closes`, true);
      }
      check(`${size} no page errors`, errors.length === 0, errors.slice(0, 3).join(" | "));
    } catch (e) {
      check(`${size} run`, false, String(e).split("\n")[0]);
      await shot("failed").catch(() => {});
    }
    await c.close();
  }
  await browser.close();
  process.exit(fails ? 1 : 0);
})();
