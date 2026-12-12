/*
 * Foreman service worker: caches the app shell only. API, WebSocket, theme and
 * MCP requests are never intercepted, so their responses are never stored.
 * vite.config.ts fills in the build id and the file list and writes dist/sw.js.
 */
const BUILD_ID = "__BUILD_ID__";
const SHELL = __SHELL__;
const CACHE = `foreman-shell-${BUILD_ID}`;
const SERVER_PATHS = /^\/(api|ws|theme|mcp)(\/|$)/;

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches.open(CACHE).then((c) => c.addAll(SHELL.map((url) => new Request(url, { cache: "reload" })))),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((k) => k.startsWith("foreman-shell-") && k !== CACHE).map((k) => caches.delete(k))),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("message", (event) => {
  if (event.data?.type === "SKIP_WAITING") self.skipWaiting();
  if (event.data?.type === "BUILD_ID") event.ports[0]?.postMessage(BUILD_ID);
});

/** A missing file is answered with index.html (SPA fallback); never store that as an asset. */
const cacheable = (res) => res.ok && !(res.headers.get("content-type") ?? "").includes("text/html");

async function asset(request) {
  const cache = await caches.open(CACHE);
  const hit = await cache.match(request);
  if (hit) return hit;
  const res = await fetch(request);
  if (cacheable(res)) await cache.put(request, res.clone());
  return res;
}

/** Network first, so a reload always gets the server's current build. */
async function page(request) {
  try {
    return await fetch(request);
  } catch (e) {
    const shell = await (await caches.open(CACHE)).match("/index.html");
    if (shell) return shell;
    throw e;
  }
}

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin || SERVER_PATHS.test(url.pathname)) return;
  if (request.mode === "navigate") event.respondWith(page(request));
  else if (url.pathname.startsWith("/assets/") || SHELL.includes(url.pathname)) event.respondWith(asset(request));
});
