// The SSH box in a printer's Config, on the Sim only: the full key path, the
// copy-paste command, and "Install key" for real, then a login with the key.
// Sim is put back on password login and its authorized_keys as it was.
// The password is read from test-printers.local.toml and never printed.
//   node scripts/ssh-key-shots.cjs      Output: .dev-logs/ssh-key/
const { execFileSync } = require("child_process");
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
const BASE = process.env.BASE || "http://127.0.0.1:9090";
const OUT = path.join(ROOT, ".dev-logs", "ssh-key");
fs.mkdirSync(OUT, { recursive: true });
const token = execFileSync(path.join(ROOT, "target", "debug", "foreman-server"), ["dev-token"], { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();

const toml = fs.readFileSync(path.join(ROOT, "test-printers.local.toml"), "utf8");
const sec = toml.split(/^\[/m).find((s) => s.startsWith("sim]")) || "";
const value = (key) => (sec.match(new RegExp(`^${key}\\s*=\\s*"?([^"\\n]*)"?`, "m")) || [])[1];

let failed = 0;
const ok = (c, m) => {
  console.log(`${c ? "PASS" : "FAIL"}  ${m}`);
  if (!c) failed++;
};

(async () => {
  const browser = await loadPlaywright().chromium.launch();
  const c = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true, serviceWorkers: "block" });
  await c.addCookies([{ name: "foreman_session", value: token, domain: "127.0.0.1", path: "/" }]);
  const page = await c.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const api = async (method, url, data) => page.request.fetch(`${BASE}${url}`, { method, data, headers: { Origin: BASE } });

  const printers = await (await api("GET", "/api/printers")).json();
  const sim = printers.find((p) => p.name === "Sim");
  if (!sim) throw new Error("no printer called Sim");
  const P = `/api/printers/${sim.id}`;
  const roots = await (await api("GET", `${P}/files/roots`)).json();
  const file = `${roots.roots.home}/.ssh/authorized_keys`;
  const read = async () => (await (await api("GET", `${P}/files/read?path=${encodeURIComponent(file)}`)).json()).content;
  const key = (await (await api("GET", "/api/ssh/public-key")).json()).public_key;
  const before = await read(); // undefined: no such file yet
  const count = (text) => (text || "").split("\n").filter((l) => l === key).length;
  const cfg = await (await api("GET", `${P}/ssh`)).json();
  const setAuth = (auth_type) =>
    api("PUT", `${P}/ssh`, {
      ssh_user: cfg.ssh_user,
      ssh_port: cfg.ssh_port,
      auth_type,
      password: auth_type === "password" ? value("ssh_password") : null,
      idle_timeout_secs: cfg.idle_timeout_secs,
    });

  const bad = await api("POST", `${P}/ssh/install-key`, { password: "not the password" });
  ok(bad.status() === 502 && (await bad.json()).code === "ssh_auth_failed", `a wrong password is refused (${bad.status()})`);

  // Without the key first (the open SFTP session stays usable).
  if (count(before) > 0) {
    await api("PUT", `${P}/files/write`, { path: file, content: before.split("\n").filter((l) => l !== key).join("\n") });
  }
  ok(count(await read()) === 0, "Sim has no Foreman key to start with");

  // The key box belongs to key login; the SFTP session opened above keeps reading.
  await setAuth("key");
  // Whatever happens below, the Sim goes back to password login.
  process.on("uncaughtExceptionMonitor", () => {});
  process.once("unhandledRejection", async (e) => {
    console.log(String(e));
    await setAuth("password");
    process.exit(1);
  });
  await page.goto(`${BASE}/printer/${sim.id}`, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  const cdp = await c.newCDPSession(page);
  const box = await page.locator('.phone-nav a[href="/fleet"]').boundingBox();
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }] });
  await page.waitForTimeout(800);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await page.waitForTimeout(600);
  await page.locator('.phone-sheet [role="tab"]', { hasText: "Config" }).first().click();
  const ssh = page.locator("section.pf-ssh");
  await ssh.scrollIntoViewIfNeeded();
  await page.waitForTimeout(1500);
  const shown = await ssh.innerText();
  ok(shown.includes(file), `shows the full path ${file}`);
  const command = await ssh.locator("pre", { hasText: /^ssh / }).innerText();
  ok(command.includes(`-p ${value("ssh_port")} ${value("ssh_user")}@${value("host")} "mkdir -p ~/.ssh`) && command.includes(key), "the command has the real user, host and key");

  await ssh.getByRole("button", { name: "Install key…" }).click();
  await ssh.getByLabel(/^Password for /).fill(value("ssh_password"));
  await page.screenshot({ path: path.join(OUT, "ssh.png") });
  await ssh.getByRole("button", { name: "Install", exact: true }).click();
  await ssh.getByRole("status").waitFor({ timeout: 30000 });
  const said = await ssh.getByRole("status").innerText();
  ok(said.startsWith("Key installed"), `logged in with the key: ${said}`);
  ok(count(await read()) === 1, "the key is in authorized_keys once");
  const again = await api("POST", `${P}/ssh/install-key`, { password: value("ssh_password") });
  ok(again.ok() && count(await read()) === 1, "installing twice adds nothing");

  if (before === undefined) await api("DELETE", `${P}/files?path=${encodeURIComponent(file)}`);
  else await api("PUT", `${P}/files/write`, { path: file, content: before });
  await setAuth("password");
  ok((await api("POST", `${P}/ssh/test`)).ok(), "Sim is back on password login");

  ok(errors.length === 0, `no page errors ${errors.join("; ")}`);
  await browser.close();
  process.exit(failed ? 1 : 0);
})();
