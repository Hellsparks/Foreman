// Headless run of the Library's G-code view (run by scripts/gcode-view-check.sh
// against its scratch server): each file opened, drawn, cut with the layer slider,
// played back, coloured by filament, and a 3MF's plates switched, at 1920x1080 and
// 390x844. Prints PASS/FAIL lines; exits 1 on any FAIL.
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
const ids = IDS.split(",").filter(Boolean).map(Number);
let fails = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}  ${name.padEnd(34)} ${detail}`);
  if (!ok) fails++;
};

/** How much of the canvas, as screenshotted, isn't the background colour (its corner). */
async function drawn(page) {
  const png = await page.locator(".gv__canvas canvas").screenshot();
  return page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const probe = document.createElement("canvas");
    probe.width = 96;
    probe.height = 96;
    const ctx = probe.getContext("2d");
    ctx.drawImage(img, 0, 0, 96, 96);
    const d = ctx.getImageData(0, 0, 96, 96).data;
    const bg = [d[0], d[1], d[2]];
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (Math.abs(d[i] - bg[0]) + Math.abs(d[i + 1] - bg[1]) + Math.abs(d[i + 2] - bg[2]) > 30) n++;
    return n / (96 * 96);
  }, png.toString("base64"));
}

(async () => {
  const browser = await loadPlaywright().chromium.launch({ args: ["--use-angle=vulkan", "--enable-gpu", "--ignore-gpu-blocklist"] });
  for (const [size, viewport] of [
    ["1920", { width: 1920, height: 1080 }],
    ["390", { width: 390, height: 844 }],
  ]) {
    const phone = size === "390";
    const errors = [];
    for (const id of ids) {
      // A fresh context per file: the Library remembers the last folder, which a
      // `?file=` link doesn't override on a phone.
      const c = await browser.newContext({ viewport, hasTouch: phone, deviceScaleFactor: 1 });
      await c.addCookies([{ name: "foreman_session", value: TOKEN, domain: "127.0.0.1", path: "/" }]);
      const page = await c.newPage();
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("response", (r) => r.status() >= 400 && r.status() !== 401 && errors.push(`${r.status()} ${r.request().method()} ${new URL(r.url()).pathname}`));
      page.on("console", (m) => m.type() === "error" && !/favicon|401|Failed to load resource/.test(m.text()) && errors.push(m.text()));
      const tag = `${size} file ${id}`;
      const shot = (name) => page.screenshot({ path: path.join(OUT, `${id}-${name}-${size}.png`) });
      try {
        await page.goto(`${BASE}/library?file=${id}`, { waitUntil: "domcontentloaded" });
        const open = page.getByRole("button", { name: "G-code view", exact: true }).first();
        await open.waitFor({ timeout: 15000 });
        const started = Date.now();
        await open.click();
        const dialog = page.getByRole("dialog", { name: /G-code view of/ });
        await dialog.waitFor({ timeout: 10000 });
        await page.locator(".gv__canvas canvas").waitFor({ timeout: 60000 });
        await page.locator(".gv__note").waitFor({ state: "detached", timeout: 60000 });
        const ms = Date.now() - started;
        await page.waitForTimeout(300);
        const whole = await drawn(page);
        check(`${tag} drawn`, whole > 0.02, `${ms} ms click to drawn, ${(whole * 100).toFixed(1)}% of the canvas`);
        await shot("1-whole");

        const label = await page.locator(".gv__layer span").first().innerText();
        const layers = Number(/\/\s*(\d+)/.exec(label)?.[1] ?? 0);
        check(`${tag} layers`, layers > 1, label);
        const slider = page.getByRole("slider", { name: "Top layer shown" });
        await slider.focus();
        for (let i = 0; i < Math.ceil(layers / 2); i++) await page.keyboard.press("ArrowLeft");
        await page.waitForTimeout(200);
        const cut = await page.locator(".gv__layer span").first().innerText();
        const cutDrawn = await drawn(page);
        check(`${tag} layer cut`, cut !== label && cutDrawn > 0, `${cut}, ${(cutDrawn * 100).toFixed(1)}% drawn`);
        await shot("2-cut");

        await page.getByRole("button", { name: "Play", exact: true }).click();
        await page.waitForTimeout(1500);
        const clock = await page.locator(".gv__clock").innerText();
        await page.getByRole("button", { name: "Pause", exact: true }).click();
        check(`${tag} playback`, !/^00:00 \//.test(clock), clock);
        await shot("3-playing");
        await page.getByRole("button", { name: "Stop", exact: true }).click();

        await page.getByRole("button", { name: "Filament", exact: true }).click();
        await page.getByRole("button", { name: "Travels", exact: true }).click();
        await page.waitForTimeout(200);
        check(`${tag} filament colours`, (await page.getByRole("button", { name: "Filament", exact: true }).getAttribute("aria-pressed")) === "true");
        await shot("4-filament-travels");
        await page.getByRole("button", { name: "Feature", exact: true }).click();
        await page.getByRole("button", { name: "Travels", exact: true }).click();

        // The nav cube turns the camera: look from the top.
        const top = page.getByRole("button", { name: "View from top", exact: true });
        const cube = page.locator(".gv__cube");
        const before = await cube.innerHTML();
        await top.click();
        await page.waitForTimeout(300);
        const after = await cube.innerHTML();
        check(`${tag} nav cube turns the view`, before !== after && (await drawn(page)) > 0.01);
        await shot("5-top");

        const plates = page.getByRole("group", { name: "Plate" }).getByRole("button");
        const n = await plates.count();
        if (n > 1) {
          await plates.nth(1).click();
          await page.locator(".gv__note").waitFor({ state: "detached", timeout: 60000 });
          await page.waitForTimeout(300);
          check(`${tag} plate 2`, (await drawn(page)) > 0.01, `${n} plates`);
          await shot("6-plate-2");
        }
        await dialog.getByRole("button", { name: "Close ×" }).click();
        await dialog.waitFor({ state: "detached", timeout: 5000 });
      } catch (e) {
        check(`${tag}`, false, String(e).split("\n")[0]);
        await shot("error").catch(() => {});
      }
      await c.close();
    }
    check(`${size} no page errors`, errors.length === 0, errors.slice(0, 4).join(" | "));
  }
  await browser.close();
  process.exit(fails ? 1 : 0);
})();
