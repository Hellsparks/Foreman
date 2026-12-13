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

/** Web Push: the server sends Declarative Web Push JSON; a push must always show something. */
self.addEventListener("push", (event) => {
  let n = {};
  try {
    n = event.data.json().notification ?? {};
  } catch {
    /* no readable payload: still show the notification below */
  }
  event.waitUntil(
    self.registration.showNotification(n.title || "Foreman", {
      body: n.body || "",
      tag: n.tag,
      // Replacing one with the same tag (a second test) is silent without this.
      renotify: Boolean(n.tag),
      icon: "/icons/icon-192.png",
      data: { url: n.navigate },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const asked = new URL(event.notification.data?.url || "/attention", self.location.origin);
  const url = asked.origin === self.location.origin ? asked.href : `${self.location.origin}/attention`;
  event.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then(async ([open]) => {
      if (!open) return self.clients.openWindow(url);
      await open.focus();
      return open.navigate(url).catch(() => self.clients.openWindow(url));
    }),
  );
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin || SERVER_PATHS.test(url.pathname)) return;
  if (request.mode === "navigate") event.respondWith(page(request));
  else if (url.pathname.startsWith("/assets/") || SHELL.includes(url.pathname)) event.respondWith(asset(request));
});
