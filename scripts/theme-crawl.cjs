// Opens every page, menu, sheet and dialog with a skin on, on desktop and phone, and lists what
// ignores it: square frames, foreign fonts, colours that aren't tokens, browser-drawn controls.
// Run through scripts/theme-crawl.sh (throwaway server; passes BASE and SETUP_CODE).
//   ACCENT=E0457B  BACKGROUND=FBEFF4   your own colours, for builtin:bubble and builtin:fieldwork
//   SKIN=builtin:bubble  MODE=dark|light VIEW=desktop|phone  ONLY=/path[,/path]  WORKERS=6  SCALE=1
// Output: PASS/FAIL lines, .dev-logs/theme-crawl/<mode>-<view>/*.png and report.json.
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

const ROOT = path.resolve(__dirname, "..");
const { BASE, SETUP_CODE, SKIN = "builtin:bubble", ONLY } = process.env;
const MODES = process.env.MODE ? [process.env.MODE] : ["dark", "light"];
const VIEWS = process.env.VIEW ? [process.env.VIEW] : ["desktop", "phone"];
const WORKERS = Number(process.env.WORKERS || 6);
const OUT = path.join(ROOT, ".dev-logs", "theme-crawl");

// ── Made-up data ───────────────────────────────────────────────────────────
async function seed(api) {
  const post = async (url, data) => {
    const r = await api.post(BASE + url, { data });
    if (!r.ok()) console.log(`note: seed ${url} → ${r.status()} ${(await r.text()).slice(0, 160)}`);
    return r.ok() ? r.json().catch(() => null) : null;
  };
  await post("/api/auth/setup", { code: SETUP_CODE, username: "owner", password: "owner-pass-123", remember: true });
  await post("/api/setup/skip");
  // TEST-NET addresses: nothing answers there, and the drivers are off anyway.
  const printer = (name, firmware, extra) =>
    post("/api/printers", {
      name, firmware, primary_url: "http://192.0.2.10", api_key: null, serial_number: null, access_code: null,
      tags: ["pla"], hardened_nozzle: false, slicer_profiles: [], sort_order: null, fail_after_checks: null, return_after_secs: null, ...extra,
    });
  await printer("Voron", "moonraker");
  await printer("A1 mini", "bambu", { primary_url: "192.0.2.11", serial_number: "0300TEST000001", access_code: "12345678" });
  await printer("MK4", "octoprint", { primary_url: "http://192.0.2.12", api_key: "test" });

  const filament = (vendor_name, name, material, colour) =>
    post("/api/filaments", {
      vendor_id: null, vendor_name, name, material, modifiers: [], abrasive: null, colour_kind: "single", colours: [colour], hue_td: null,
      extruder_temp: 215, bed_temp: 60, density: 1.24, diameter: 1.75, price: 249, url: null, article_number: null, comment: null,
      external_id: null, weight: 1000, spool_weight: 200,
    });
  const fils = [
    await filament("Prusament", "Galaxy Black", "PLA", "2B2B33"),
    await filament("Polymaker", "Coral", "PLA", "FF7F6E"),
    await filament("eSun", "Mint", "PETG", "8FDCC0"),
  ].filter(Boolean);
  for (const [i, f] of fils.entries()) {
    await post("/api/spools", { filament_id: f.id, new_filament: null, initial_weight: 1000, spool_weight: 200, location: ["Shelf A1", "Dry box"][i % 2], lot_nr: null, price: 249, comment: null, quantity: 2 });
  }
  const simDir = path.join(ROOT, "scripts", "sim");
  for (const f of fs.readdirSync(simDir).filter((x) => x.endsWith(".gcode"))) {
    await api.post(`${BASE}/api/library/upload?path=`, { multipart: { file: { name: f, mimeType: "text/plain", buffer: fs.readFileSync(path.join(simDir, f)) } } });
  }
  const stl = path.join(ROOT, "crates/foreman-core/assets/calistar/stl/calistar/calistar_120x3.stl");
  await api.post(`${BASE}/api/library/upload?path=`, { multipart: { file: { name: "star.stl", mimeType: "model/stl", buffer: fs.readFileSync(stl) } } });
  await post("/api/library/folders", { path: "", name: "Brackets" });
  const lib = await (await api.get(`${BASE}/api/library`)).json().catch(() => null);
  const file = (Array.isArray(lib) ? lib : lib?.entries ?? []).find((e) => /\.gcode$/.test(e.name));
  if (file) {
    const plate = { name: "Plate 1", file_id: file.id, copies: 3, tools: [{ tool: 0, slot: "body" }] };
    await post("/api/templates", { name: "Chess set", category: "Games", notes: "Two colours", thumb_file_id: null, slots: [{ key: "body", hex: "FF7F6E", label: "PLA Coral", allow_swap: true }], plates: [plate] });
    const t = await (await api.get(`${BASE}/api/templates`)).json().catch(() => []);
    if (t[0]) await post("/api/projects", { template_id: t[0].id, name: "Chess for Anna", due_date: "2030-03-14", sets: 1, slots: [], spools: [], queue_all: false, accept_manual_swaps: true });
    const printers = await (await api.get(`${BASE}/api/printers`)).json();
    for (const p of printers.slice(0, 2)) await post("/api/queue", { file_id: file.id, printer_id: p.id, accept_manual_swaps: true });
    for (const p of printers) await post("/api/maintenance/tasks", { printer_id: p.id, name: "Lube the rails", notes: null, basis: "hours", interval: 200, every_days: null, start_now: true });
  }
  await post("/api/users", { username: "anna", display_name: "Anna", password: "anna-pass-123", role: "operator" });
  await post("/api/auth/api-keys", { name: "Home Assistant" });
}

// Drivers are off, so every printer is offline. In the browser only: make them busy, so the live
// cards, controls and tabs show too.
const temp = (actual, target) => ({ actual, target });
const LIVE = {
  state: "printing", nozzle: temp(214.8, 215), bed: temp(59.9, 60), progress: 0.63, filename: "benchy_plate_1.gcode", print_duration: 4210,
  display_message: null, layer: 118, total_layers: 240, remaining_time: 2510, fans: { part_fan: 80, aux_fan: null, chamber_fan: null, heatbreak_fan: null },
  ams_trays: [{ slot: 0, color: "FF7F6E", material: "PLA", remaining: 71 }, { slot: 1, color: "8FDCC0", material: "PETG", remaining: 40 }],
  tray_identity: [], hms_codes: [], print_end: null, print_message: null, filament_used_mm: 8000, tool_estimates_mm: [], print_end_guessed: false,
  machine: { nozzles: [], chamber: null, ams_units: [], lights: [{ node: "led", label: "Chamber light", mode: "on", rgb: true, color: "FFD8A8" }] },
  waiting_at_printer: false, tool_used_mm: [], streamed_by_foreman: false,
};
const STATES = [{}, { state: "paused" }, { state: "idle", progress: null, filename: null, layer: null, total_layers: null, remaining_time: null }];
const busy = (list) =>
  list.map((p, i) => ({
    ...p,
    status: { ...LIVE, ...STATES[i % STATES.length] },
    control_unsupported: null,
    capabilities: { ...p.capabilities, watch_only: false, console: true, macros: true, jog: true, z_babystep: true, motors_off: true, extruder: true, set_temps: true, print_control: true, webcam: true, files: true, send: true, fans: true, speed_levels: i === 1 },
  }));

const PAGES = [
  "/fleet", "/printer/1", "/printer/1?tab=Config", "/printer/2", "/printer/3", "/jobs", "/jobs/queue", "/jobs/history", "/jobs/stats", "/library", "/library#slicer", "/models",
  "/projects", "/projects/new", "/projects/templates", "/projects/templates/new", "/projects/templates/1", "/projects/1",
  "/filament", ...["filaments", "inventory", "vendors", "locations", "printers"].map((t) => `/filament?tab=${t}`),
  "/service", "/tools", "/tools/calibration", "/attention", "/setup", "/dev/components",
  ...["appearance", "model-sites", "printers", "slicing", "slicers", "filament", "integrations", "people", "security", "remote", "notifications", "backup", "setup", "about"].map((s) => `/settings/${s}`),
].filter((p) => !ONLY || ONLY.split(",").some((o) => p.startsWith(o)));

// ── In the page ────────────────────────────────────────────────────────────
function audit(tokens) {
  const probe = document.createElement("i");
  document.body.appendChild(probe);
  const rgb = (c) => ((probe.style.color = ""), (probe.style.color = c), getComputedStyle(probe).color.replace(/^rgba?\((\d+), (\d+), (\d+).*$/, "$1,$2,$3"));
  const root = getComputedStyle(document.documentElement);
  const palette = new Set(tokens.map((t) => rgb(root.getPropertyValue(t).trim())));
  probe.remove();
  const fonts = [root.getPropertyValue("--fw-font-body"), root.getPropertyValue("--fw-font-mono"), "JetBrains Mono"].map((f) => f.split(",")[0].replace(/["']/g, "").trim());
  const parts = (c) => { const m = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(c); return m ? { key: `${m[1]},${m[2]},${m[3]}`, a: m[4] === undefined ? 1 : Number(m[4]) } : null; };
  const label = (el) => {
    const own = typeof el.className === "string" && el.className.trim() ? "." + el.className.trim().split(/\s+/).join(".") : "";
    if (own) return el.tagName.toLowerCase() + own;
    const up = el.parentElement?.closest("[class]");
    return `${up && typeof up.className === "string" ? "." + up.className.trim().split(/\s+/)[0] + " " : ""}${el.tagName.toLowerCase()}${el.getAttribute("style") ? "[style]" : ""}`;
  };
  const out = [];
  const say = (kind, el, detail) => out.push({ kind, el: label(el), detail, text: (el.textContent || "").trim().slice(0, 40) });
  for (const el of document.querySelectorAll("body *")) {
    if (el.closest("svg, canvas, [data-swatch]") || el.closest("[inert]")) continue;
    const r = el.getBoundingClientRect();
    if (r.width < 6 || r.height < 6) continue;
    const s = getComputedStyle(el);
    if (s.visibility !== "visible" || s.display === "none" || s.opacity === "0") continue;
    if (el.tagName === "SELECT" || el.tagName === "DATALIST" || el.matches('input[type="date"], input[type="time"], input[list]')) say("native", el, el.type || el.tagName);
    if ([...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) || el.matches('input:not([type="checkbox"], [type="radio"], [type="range"], [type="color"]), textarea')) {
      const f = s.fontFamily.split(",")[0].replace(/["']/g, "").trim();
      if (!fonts.includes(f)) say("font", el, f);
      const c = parts(s.color);
      if (c && !palette.has(c.key)) say("colour", el, s.color);
    }
    const sides = ["Top", "Right", "Bottom", "Left"].filter((d) => parseFloat(s[`border${d}Width`]) > 0 && s[`border${d}Style`] !== "none" && (parts(s[`border${d}Color`])?.a ?? 1) > 0.05);
    const bg = parts(s.backgroundColor);
    const inline = el.getAttribute("style") || "";
    if (bg && bg.a > 0.05 && !palette.has(bg.key) && !/background/.test(inline) && !/scrim|overlay|ex-dot/.test(label(el))) say("colour", el, `background ${s.backgroundColor}`);
    const square = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].every((k) => parseFloat(s[`border${k}Radius`]) === 0);
    const fullWidth = r.width >= innerWidth - 2;
    if (square && !fullWidth && sides.length >= 3 && !/^(TD|TH|TR)$/.test(el.tagName)) {
      const same = (sib) => sib && sib.tagName === el.tagName && sib.className === el.className.replace?.(/ ?\S*(--on|--active)\S*/g, "");
      const joined = el.previousElementSibling?.tagName === el.tagName && el.nextElementSibling?.tagName === el.tagName;
      if (!joined && !same(null)) say("square", el, `${Math.round(r.width)}×${Math.round(r.height)}`);
    } else if (square && !fullWidth && sides.length < 3 && bg && bg.a > 0.05 && r.height > 14) {
      // A fill of its own with square corners that touches no rounded, clipping parent.
      let p = el.parentElement;
      while (p && !(parts(getComputedStyle(p).backgroundColor)?.a > 0.05)) p = p.parentElement;
      const clipped = p && getComputedStyle(p).overflowX !== "visible" && parseFloat(getComputedStyle(p).borderTopLeftRadius) > 0;
      if (p && !clipped && getComputedStyle(p).backgroundColor !== s.backgroundColor) say("square-fill", el, `${Math.round(r.width)}×${Math.round(r.height)}`);
    }
  }
  return { findings: out, wide: document.documentElement.scrollWidth > innerWidth + 1 };
}

const COLOURS = ["background", "surface", "raised", "text", "muted", "border", "accent", "accent-hover", "on-accent", "button-hover", "focus", "success", "warning", "danger", "info", "success-bg", "warning-bg", "danger-bg", "info-bg"].map((n) => `--fw-${n}`);

/** Things on the page that open something: marks each with data-crawl and returns its name. */
function openers() {
  const seen = new Set();
  const list = [];
  for (const el of document.querySelectorAll('button, [role="tab"], summary')) {
    if (el.disabled || el.closest("[inert]") || !el.getClientRects().length) continue;
    const name = (el.getAttribute("aria-label") || el.textContent || "").trim().replace(/\s+/g, " ");
    const opens =
      el.hasAttribute("aria-haspopup") || el.getAttribute("aria-expanded") === "false" || el.matches('[role="tab"][aria-selected="false"], summary') ||
      /(…|⋯|▾|›)$/.test(name) || /^(new|add|edit|import|invite|send|upload|delete|remove|revoke|load|assign|move|rename|more|filter|customi[sz]e|details|set up|cancel)\b/i.test(name);
    if (!opens) continue;
    const key = `${el.className}|${name.replace(/\d+/g, "#").slice(0, 30)}`;
    const cls = [...seen].filter((k) => k.startsWith(`${el.className}|`)).length;
    if (seen.has(key) || cls >= 5) continue;
    seen.add(key);
    el.setAttribute("data-crawl", String(list.length));
    list.push(name.slice(0, 40) || el.className);
  }
  return list;
}

// ── Crawl ──────────────────────────────────────────────────────────────────
(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const owner = await browser.newContext();
  await seed(owner.request);
  const state = await owner.storageState();
  await owner.close();

  const report = {};
  const errors = new Set();
  let states = 0;
  const jobs = MODES.flatMap((mode) => VIEWS.flatMap((view) => PAGES.map((url) => ({ mode, view, url }))));

  const work = async () => {
    for (let job; (job = jobs.shift()); ) {
      const { mode, view, url } = job;
      const dir = path.join(OUT, `${mode}-${view}`);
      fs.mkdirSync(dir, { recursive: true });
      const c = await browser.newContext({
        storageState: state,
        reducedMotion: "reduce", // no colours caught halfway through a transition
        deviceScaleFactor: Number(process.env.SCALE || 1),
        ...(view === "phone" ? { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true } : { viewport: { width: 1440, height: 900 } }),
      });
      await c.addInitScript(([m]) => localStorage.setItem("fw-mode", m), [mode]);
      if (fs.existsSync(path.join(OUT, "skin.json"))) {
        const theme = fs.readFileSync(path.join(OUT, "skin.json"), "utf8");
        await c.addInitScript(([t, id]) => { localStorage.setItem("fw-user-theme", t); localStorage.setItem("fw-user-theme-id", id); }, [theme, SKIN]);
      }
      await c.route("**/api/printers", async (route) => {
        if (route.request().method() !== "GET") return route.continue();
        const r = await route.fetch().catch(() => null);
        if (!r) return route.abort().catch(() => {});
        const list = await r.json().catch(() => null);
        return route.fulfill({ response: r, json: Array.isArray(list) ? busy(list) : list });
      });
      const page = await c.newPage();
      page.on("pageerror", (e) => errors.add(`${url}: ${e.message.slice(0, 160)}`));
      page.on("dialog", (d) => { note(`${url} [browser dialog]`, view, [{ kind: "native", el: "window." + d.type(), detail: d.message() }]); void d.dismiss(); });
      const base = `${url.slice(1).replace(/\W+/g, "-") || "home"}`;
      const go = async () => {
        await page.goto(BASE + url, { waitUntil: "load" });
        await page.locator(".shell, .auth__frame, .su").first().waitFor({ timeout: 8000 }).catch(() => {});
        await page.waitForTimeout(450);
        if (!url.endsWith("#slicer")) return;
        // The slicer window has no address of its own: open it on the model, as "Slice" does.
        await page.evaluate(async () => {
          const lib = await (await fetch("/api/library")).json();
          const model = (Array.isArray(lib) ? lib : lib.entries).find((e) => /\.stl$/.test(e.name));
          window.dispatchEvent(new CustomEvent("foreman:open-slicer", { detail: { libraryIds: [model.id] } }));
        });
        await page.locator(".slx").waitFor({ timeout: 8000 });
        await page.waitForTimeout(900);
      };
      const look = async (name) => {
        states++;
        // Finish running transitions, or a colour is caught halfway.
        await page.evaluate(() => document.getAnimations().forEach((a) => a.effect?.getComputedTiming().endTime !== Infinity && a.finish()));
        const { findings, wide } = await page.evaluate(audit, COLOURS);
        if (wide) findings.push({ kind: "wide", el: "page scrolls sideways", detail: "" });
        note(name, view, findings);
        await page.screenshot({ path: path.join(dir, `${name.replace(/[^\w.-]+/g, "_").slice(0, 90)}.png`) });
      };
      try {
        await go();
        await look(base);
        const names = await page.evaluate(openers);
        for (const [i, name] of names.entries()) {
          if (i) { await go(); await page.evaluate(openers); }
          const before = await page.evaluate(() => document.querySelectorAll("body *").length);
          const ok = await page.locator(`[data-crawl="${i}"]`).click({ timeout: 1500 }).then(() => true, () => false);
          if (!ok) continue;
          await page.waitForTimeout(320);
          const after = await page.evaluate(() => document.querySelectorAll("body *").length);
          if (after !== before || (await page.locator('[data-open="true"], dialog[open]').count())) await look(`${base}--${i}-${name}`);
        }
      } catch (e) {
        console.log(`note: ${mode} ${view} ${url}: ${String(e).split("\n")[0].slice(0, 160)}`);
      }
      await c.close();
    }
  };
  function note(name, view, findings) {
    for (const f of findings) {
      const k = `${f.kind}  ${f.el}`;
      const e = (report[k] ??= { n: 0, kind: f.kind, detail: f.detail, text: f.text, where: [] });
      e.n++;
      const at = `${view}:${name}`;
      if (e.where.length < 4 && !e.where.includes(at)) e.where.push(at);
    }
  }

  await prepareSkin(browser, state);
  await Promise.all(Array.from({ length: WORKERS }, work));
  await browser.close();
  fs.writeFileSync(path.join(OUT, "report.json"), JSON.stringify(report, null, 2));
  const rows = Object.entries(report).sort((a, b) => a[0].localeCompare(b[0]));
  for (const [k, v] of rows) console.log(`${k}  ×${v.n}  ${v.detail}  ${v.where[0]}`);
  const bad = rows.filter(([, v]) => v.kind !== "square-fill");
  console.log(`${errors.size ? "FAIL" : "PASS"} page errors: ${[...errors].join(" | ") || "none"}`);
  console.log(`${bad.length ? "FAIL" : "PASS"} ${states} states opened, ${bad.length} kinds of element ignore the skin`);
  process.exit(bad.length || errors.size ? 1 : 0);
})();

/** Pick the skin the way a person does (Settings → Appearance), and keep it for every page. */
async function prepareSkin(browser, storageState) {
  fs.rmSync(OUT, { recursive: true, force: true });
  fs.mkdirSync(OUT, { recursive: true });
  if (SKIN === "none") return;
  const c = await browser.newContext({ storageState, viewport: { width: 1440, height: 900 } });
  const page = await c.newPage();
  await page.goto(`${BASE}/settings/appearance`);
  const want = SKIN.replace("builtin:", "");
  const row = page.locator(".ths__skin", { hasText: new RegExp(want, "i") }).first();
  await row.locator("label").first().click({ timeout: 15000 });
  for (const [part, hex] of [["accent", process.env.ACCENT], ["background", process.env.BACKGROUND]]) {
    if (!hex) continue;
    await row.locator(`button[aria-label*=" ${part}: "]`).click();
    await page.locator(".ui-colour__hex").fill(hex);
    await page.keyboard.press("Escape");
  }
  await page.waitForFunction(() => localStorage.getItem("fw-user-theme-id"));
  fs.writeFileSync(path.join(OUT, "skin.json"), await page.evaluate(() => localStorage.getItem("fw-user-theme")));
  await c.close();
}
