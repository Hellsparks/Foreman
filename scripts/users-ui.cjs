// People and permissions (doc 22 W1, W2, W4) in a headless browser. Run through
// scripts/users-e2e.sh, which starts a throwaway server and passes BASE and SETUP_CODE.
// Output: PASS/FAIL lines, screenshots in .dev-logs/users-ui/.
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
const BASE = process.env.BASE;
const CODE = process.env.SETUP_CODE;
const OUT = path.join(ROOT, ".dev-logs", "users-ui");
fs.mkdirSync(OUT, { recursive: true });

let failed = 0;
const ok = (cond, msg) => {
  console.log(`${cond ? "PASS" : "FAIL"} ${msg}`);
  if (!cond) failed++;
};
const shot = (page, name) => page.screenshot({ path: path.join(OUT, `${name}.png`), fullPage: true });

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const errors = [];
  const ctx = async (opts) => {
    const c = await browser.newContext(opts);
    c.on("page", (p) => p.on("pageerror", (e) => errors.push(String(e))));
    return c;
  };
  const desktop = { viewport: { width: 1400, height: 900 } };
  const phone = { viewport: { width: 375, height: 812 }, isMobile: true, hasTouch: true };

  // ── Owner sets the server up ────────────────────────────────────────────
  const owner = await ctx(desktop);
  const op = await owner.newPage();
  let r = await op.request.post(`${BASE}/api/auth/setup`, {
    data: { code: CODE, username: "owner", password: "owner-pass-123", remember: true },
  });
  ok(r.ok(), `setup creates the owner (${r.status()})`);
  const me = await (await op.request.get(`${BASE}/api/auth/me`)).json();
  ok(me.role === "owner" && me.permissions.includes("users.manage"), `owner /me: role ${me.role}, ${me.permissions.length} permissions`);
  // A fresh server opens the setup wizard once per load; skip it like an owner would.
  r = await op.request.post(`${BASE}/api/setup/skip`);
  ok(r.ok(), `setup wizard skipped (${r.status()})`);

  await op.goto(`${BASE}/settings/people`);
  await op.getByRole("heading", { name: "People" }).waitFor({ timeout: 15000 });
  await op.locator(".ppl-row", { hasText: "@owner" }).waitFor({ timeout: 10000 });
  ok(true, "People lists the owner");
  ok(await op.locator(".rail__link", { hasText: "Tools" }).isVisible(), "owner sees every page in the rail");

  // ── W1: invite Anna as Operator ──────────────────────────────────────────
  await op.getByRole("button", { name: "Add person" }).click();
  await op.getByLabel("Name").fill("Anna");
  ok(await op.locator('.ppl-role input[value="owner"]').count() === 0 && await op.locator(".ppl-role").count() === 3,
    "role cards offer Admin, Operator, Viewer, never Owner");
  await shot(op, "01-add-person");
  await op.getByRole("button", { name: "Create invite link" }).click();
  const url = (await op.locator(".ppl-link__url").textContent({ timeout: 10000 })).trim();
  ok(/\/join#fmi_/.test(url), `invite link has the token in the fragment: ${url.replace(/#.*/, "#…")}`);
  ok(await op.locator(".ppl-link__qr svg").count() === 1, "invite shows a QR code");
  await shot(op, "02-invite-link");
  await op.getByRole("button", { name: "Done" }).click();
  await op.locator(".ppl-row", { hasText: "Invited" }).waitFor();
  ok(true, "Anna is listed as Invited");

  // Anna opens the link on her phone.
  const anna = await ctx(phone);
  const ap = await anna.newPage();
  await ap.goto(url);
  await ap.getByText("invited Anna as Operator").waitFor({ timeout: 15000 });
  await shot(ap, "03-join-phone");
  await ap.getByLabel("Username").fill("anna");
  await ap.locator('input[autocomplete="new-password"]').first().fill("anna-pass-123");
  await ap.getByLabel("Repeat password").fill("anna-pass-123");
  await ap.getByRole("button", { name: "Join" }).click();
  await ap.waitForURL(/\/fleet/, { timeout: 15000 });
  ok(true, "Anna joins and lands on Fleet, signed in");
  const annaMe = await (await ap.request.get(`${BASE}/api/auth/me`)).json();
  ok(annaMe.role === "operator", `Anna's role is ${annaMe.role}`);
  r = await ap.request.post(`${BASE}/api/auth/link/redeem`, { data: { token: url.split("#")[1], username: "x", password: "xxxxxxxxxxxx" } });
  ok(r.status() >= 400, `the invite link works only once (${r.status()})`);

  // W2 as Operator: hidden settings sections, locked Add printer.
  await ap.goto(`${BASE}/settings`);
  await ap.locator(".set-nav").waitFor();
  const sections = await ap.locator(".set-nav__link").allTextContents();
  ok(!sections.includes("People") && !sections.includes("Backup") && sections.includes("Security & access"),
    `Operator settings: ${sections.join(", ")}`);
  await ap.goto(`${BASE}/fleet`);
  await ap.getByText("Ask an admin to add one").waitFor({ timeout: 10000 });
  ok(true, "Operator's empty Fleet says to ask an admin instead of offering setup");
  await shot(ap, "04-operator-fleet-phone");
  // Desktop: the header's Add printer stays visible, locked.
  await ap.setViewportSize({ width: 1400, height: 900 });
  await ap.reload();
  const add = ap.locator("[data-locked]", { hasText: "Add printer" });
  await add.first().waitFor({ timeout: 10000 });
  ok((await add.first().getAttribute("title"))?.startsWith("Needs: "), `Add printer is locked: "${await add.first().getAttribute("title")}"`);
  await shot(ap, "04b-operator-fleet-desktop");
  r = await ap.request.post(`${BASE}/api/printers`, { data: { name: "x", firmware: "klipper", host: "127.0.0.1" } });
  const body = await r.json().catch(() => ({}));
  ok(r.status() === 403 && /needs printer\.manage/.test(body.error || ""), `server refuses: ${r.status()} ${body.error}`);

  // ── Temporary password for Victor (Viewer) ───────────────────────────────
  await op.goto(`${BASE}/settings/people`);
  await op.getByRole("button", { name: "Add person" }).click();
  await op.getByLabel("Name").fill("Victor");
  await op.locator(".ppl-role", { hasText: "Viewer" }).click();
  await op.getByRole("button", { name: "Set a temporary password instead" }).click();
  await op.getByLabel("Username").fill("victor");
  await op.getByLabel("Temporary password").fill("temp-pass-123");
  await op.getByRole("button", { name: "Create person" }).click();
  await op.getByText("Victor can sign in now").waitFor();
  ok(true, "Victor created with a temporary password");
  await op.getByRole("button", { name: "Done" }).click();

  const victor = await ctx(desktop);
  const vp = await victor.newPage();
  r = await vp.request.post(`${BASE}/api/auth/login`, { data: { username: "VICTOR", password: "temp-pass-123", remember: true } });
  ok(r.ok(), `Victor signs in (username is case-insensitive) (${r.status()})`);
  r = await vp.request.get(`${BASE}/api/printers`);
  ok(r.status() === 403, `before changing the password nothing else answers (${r.status()})`);
  await vp.goto(`${BASE}/fleet`);
  await vp.getByText("Pick your own password").waitFor({ timeout: 15000 });
  await shot(vp, "05-change-password");
  await vp.getByLabel("Temporary password").fill("temp-pass-123");
  await vp.getByLabel("New password").fill("victor-pass-123");
  await vp.getByLabel("Repeat password").fill("victor-pass-123");
  await vp.getByRole("button", { name: "Save and continue" }).click();
  await vp.locator(".rail").waitFor({ timeout: 15000 });
  const rail = await vp.locator(".rail__link").allTextContents();
  ok(!rail.some((t) => t.includes("Tools")), `Viewer rail has no Tools: ${rail.join(", ")}`);
  const start = vp.locator('[aria-label="Send a file to a printer"]');
  ok((await start.getAttribute("data-locked")) !== null, `Viewer's Start print is locked: "${await start.getAttribute("title")}"`);
  await vp.goto(`${BASE}/tools`);
  await vp.getByText("Not available").waitFor();
  ok(true, "a typed URL to a page the Viewer can't open says what it needs");
  await shot(vp, "06-viewer-no-access");

  // ── W4: role change signs Anna out; disable blocks Victor ────────────────
  await op.goto(`${BASE}/settings/people`);
  await op.locator(".ppl-row__head", { hasText: "@anna" }).click();
  await op.locator(".ppl-panel .ui-select").click();
  await op.getByRole("option", { name: "Viewer" }).click();
  await op.getByText("Role changed").waitFor();
  await shot(op, "07-person-panel");
  r = await ap.request.get(`${BASE}/api/auth/me`);
  ok(r.status() === 401, `Anna is signed out after the role change (${r.status()})`);

  await op.locator(".ppl-row__head", { hasText: "@victor" }).click();
  await op.locator(".ppl-panel").getByRole("button", { name: "Disable" }).click();
  await op.locator(".ppl-row", { hasText: "@victor" }).locator(".ui-status-chip", { hasText: "Disabled" }).waitFor();
  r = await vp.request.get(`${BASE}/api/auth/me`);
  ok(r.status() === 401, `Victor's session ends when disabled (${r.status()}${r.ok() ? ` as ${(await r.json()).username}` : ""})`);
  r = await vp.request.post(`${BASE}/api/auth/login`, { data: { username: "victor", password: "victor-pass-123" } });
  ok(r.status() === 403, `a disabled person can't sign in (${r.status()})`);

  const owner2 = await (await op.request.get(`${BASE}/api/users`)).json();
  const ownerRow = owner2.users.find((u) => u.role === "owner");
  r = await op.request.patch(`${BASE}/api/users/${ownerRow.id}`, { data: { role: "viewer" } });
  ok(r.status() === 403, `the owner can't be changed (${r.status()})`);

  const audit = await (await op.request.get(`${BASE}/api/audit?limit=200`)).json();
  const actions = new Set(audit.map((e) => e.action));
  ok(["user.invite", "user.join", "user.create", "user.update"].every((a) => actions.has(a)), `audit has ${[...actions].filter((a) => a.startsWith("user.")).join(", ")}`);

  await shot(op, "08-people-list");
  ok(errors.length === 0, `no page errors${errors.length ? `: ${errors.slice(0, 3).join(" | ")}` : ""}`);
  await browser.close();
  console.log(failed ? `${failed} FAILED` : "ALL PASS");
  process.exit(failed ? 1 : 0);
})().catch((e) => {
  console.log(`FAIL ${String(e).split("\n")[0]}`);
  process.exit(1);
});
