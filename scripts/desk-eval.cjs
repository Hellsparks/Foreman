// Evaluate JS in a Foreman desktop webview through WebKitGTK's remote inspector
// (scripts/desktop-dev.sh starts the app with WEBKIT_INSPECTOR_HTTP_SERVER).
// Never injects OS input: everything happens inside the page.
//
//   node scripts/desk-eval.cjs list
//   node scripts/desk-eval.cjs eval <title-or-url-substring> '<js expression>'
//   node scripts/desk-eval.cjs shot <title-or-url-substring> <out.png>   (page snapshot)
//
// The expression may return a promise; the result is printed as JSON.
const http = require("http");
const fs = require("fs");
const path = require("path");
const WebSocket = require(path.join(__dirname, "../frontend/node_modules/ws"));

const HOST = process.env.INSPECTOR || "127.0.0.1:9222";

function get(url) {
  return new Promise((res, rej) =>
    http.get(url, (r) => { let b = ""; r.on("data", (d) => (b += d)); r.on("end", () => res(b)); }).on("error", rej));
}

async function targets() {
  const html = await get(`http://${HOST}/`);
  const out = [];
  const re = /<div class="targetname">([^<]*)<\/div><div class="targeturl">([^<]*)<\/div>.*?ws=' \+ window\.location\.host \+ '([^']+)'/g;
  for (let m; (m = re.exec(html)); ) out.push({ title: m[1], url: m[2], socket: m[3] });
  return out;
}

function session(socketPath) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`ws://${HOST}${socketPath}`);
    let id = 0, pageTarget = null;
    const contexts = [];
    const pending = new Map();
    const ready = [];
    ws.on("error", reject);
    ws.on("message", (raw) => {
      const msg = JSON.parse(raw.toString());
      if (msg.method === "Target.targetCreated") {
        const t = msg.params.targetInfo;
        if (t.type === "page" && !pageTarget) { pageTarget = t.targetId; ready.splice(0).forEach((f) => f()); }
      } else if (msg.method === "Target.dispatchMessageFromTarget") {
        const inner = JSON.parse(msg.params.message);
        if (inner.id && pending.has(inner.id)) { pending.get(inner.id)(inner); pending.delete(inner.id); }
        else if (inner.method === "Runtime.executionContextCreated") contexts.push(inner.params.context);
      }
    });
    ws.on("open", () => {
      const send = (method, params = {}) => new Promise((res) => {
        const go = () => {
          const mid = ++id;
          pending.set(mid, res);
          ws.send(JSON.stringify({ id: 100000 + mid, method: "Target.sendMessageToTarget",
            params: { targetId: pageTarget, message: JSON.stringify({ id: mid, method, params }) } }));
        };
        pageTarget ? go() : ready.push(go);
      });
      resolve({ send, contexts, close: () => ws.close() });
    });
  });
}

async function pick(match) {
  const ts = await targets();
  // "main": the main window (any page that is not a native-UI popup).
  const t = match === "main"
    ? ts.find((x) => !x.url.includes("window=native-ui"))
    : ts.find((x) => x.title.includes(match) || x.url.includes(match));
  if (!t) throw new Error(`no target matching "${match}" in ${JSON.stringify(ts)}`);
  return t;
}

async function main() {
  const argv = process.argv.slice(2);
  // --frame <url-substring>: evaluate inside that (i)frame instead of the page.
  let frameMatch = null;
  const fi = argv.indexOf("--frame");
  if (fi >= 0) { frameMatch = argv[fi + 1]; argv.splice(fi, 2); }
  const [cmd, match, arg] = argv;
  if (cmd === "list") { console.log(JSON.stringify(await targets(), null, 1)); return; }
  const t = await pick(match);
  const s = await session(t.socket);
  try {
    if (cmd === "eval") {
      const expr = `(async () => { const __r = await (${arg}); return JSON.stringify(__r ?? null); })()`;
      let contextId;
      if (frameMatch) {
        await s.send("Runtime.enable");
        const tree = await s.send("Page.getResourceTree");
        const frames = [];
        const walk = (n) => { frames.push(n.frame); (n.childFrames || []).forEach(walk); };
        walk(tree.result.frameTree);
        const fr = frames.find((f) => f.url.includes(frameMatch));
        if (!fr) throw new Error(`no frame matching "${frameMatch}" in ${JSON.stringify(frames.map((f) => f.url))}`);
        await new Promise((r) => setTimeout(r, 200));
        const ctx = s.contexts.find((c) => c.frameId === fr.id && (c.type === "normal" || c.isPageContext));
        if (!ctx) throw new Error(`no script context for frame ${fr.url}`);
        contextId = ctx.id;
      }
      // WebKit has no awaitPromise on evaluate: evaluate to a promise, then await it.
      const p = await s.send("Runtime.evaluate", { expression: expr, ...(contextId ? { contextId } : {}) });
      if (p.error) throw new Error(JSON.stringify(p.error));
      if (p.result.wasThrown) throw new Error(JSON.stringify(p.result.result));
      const r = await s.send("Runtime.awaitPromise", { promiseObjectId: p.result.result.objectId, returnByValue: true });
      if (r.error) throw new Error(JSON.stringify(r.error));
      if (r.result.wasThrown) throw new Error(r.result.result.description || JSON.stringify(r.result.result));
      console.log(r.result.result.value);
    } else if (cmd === "shot") {
      const dim = await s.send("Runtime.evaluate", {
        expression: "JSON.stringify([innerWidth, innerHeight])", returnByValue: true });
      const [w, h] = JSON.parse(dim.result.result.value);
      const r = await s.send("Page.snapshotRect", { x: 0, y: 0, width: w, height: h, coordinateSystem: "Viewport" });
      if (r.error) throw new Error(JSON.stringify(r.error));
      const data = r.result.dataURL.replace(/^data:image\/png;base64,/, "");
      fs.mkdirSync(path.dirname(arg), { recursive: true });
      fs.writeFileSync(arg, Buffer.from(data, "base64"));
      console.log(`${arg} ${w}x${h}`);
    } else throw new Error("usage: list | eval <match> <expr> | shot <match> <out.png>");
  } finally { s.close(); }
}

main().catch((e) => { console.error(e.message || e); process.exit(1); });
