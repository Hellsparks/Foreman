// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import manifestSource from "../../public/manifest.webmanifest?raw";
import swSource from "./sw.js?raw";
import InstallItem from "./InstallItem";
import { DISMISS_KEY, initInstallCapture, installOffer } from "./install";
import { offer } from "./update";

const mem = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});
(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

describe("manifest", () => {
  const m = JSON.parse(manifestSource);
  // Vitest empties CSS imports, so the tokens are read from disk.
  const testFile = (expect.getState().testPath ?? "").replace(/\\/g, "/");
  const tokens = readFileSync(testFile.replace(/pwa\/[^/]+$/, "design/tokens.css"), "utf8");
  const dark = tokens.match(/\[data-fw-theme="fieldwork"\]\[data-fw-mode="dark"\] \{\s*--fw-background:\s*(#\w+)/)?.[1];

  it("is an installable standalone app", () => {
    expect([m.name, m.short_name, m.start_url, m.display]).toEqual(["Foreman", "Foreman", "/", "standalone"]);
    const have = m.icons.map((i: { sizes: string; purpose: string }) => `${i.sizes} ${i.purpose}`);
    expect(have).toEqual(["192x192 any", "512x512 any", "192x192 maskable", "512x512 maskable"]);
  });

  it("takes its colours from the Fieldwork dark background", () => {
    expect(dark).toBeTruthy();
    expect([m.theme_color, m.background_color]).toEqual([dark, dark]);
  });
});

/** Runs sw.js against a fake worker scope and returns what it does with a request. */
function worker() {
  const listeners: Record<string, (e: unknown) => void> = {};
  const self = {
    location: { origin: "https://foreman.local" },
    addEventListener: (type: string, fn: (e: unknown) => void) => void (listeners[type] = fn),
  };
  const stored: string[] = [];
  const cache = { match: async () => undefined, put: async (r: { url: string }) => void stored.push(r.url) };
  const caches = { open: async () => cache };
  let response = new Response("x", { headers: { "content-type": "text/javascript" } });
  const fetch = async () => response;
  new Function("self", "caches", "fetch", swSource.replace("__SHELL__", '["/index.html"]'))(self, caches, fetch);
  const run = async (path: string, init: { mode?: string; method?: string; res?: Response; origin?: string } = {}) => {
    if (init.res) response = init.res;
    let handled: Promise<Response> | null = null;
    const request = { url: (init.origin ?? self.location.origin) + path, method: init.method ?? "GET", mode: init.mode ?? "cors" };
    listeners.fetch({ request, respondWith: (p: Promise<Response>) => void (handled = p) });
    await handled;
    return handled !== null;
  };
  return { run, stored };
}

describe("service worker", () => {
  it("never touches API, WebSocket, theme or MCP requests", async () => {
    const w = worker();
    for (const path of ["/api/health", "/api/library/1/download", "/ws/events", "/theme/custom.css", "/mcp"]) {
      expect(await w.run(path)).toBe(false);
      expect(await w.run(path, { mode: "navigate" })).toBe(false);
    }
    expect(await w.run("/assets/a.js", { method: "POST" })).toBe(false);
    expect(await w.run("/assets/a.js", { origin: "https://elsewhere.example" })).toBe(false);
    expect(w.stored).toEqual([]);
  });

  it("caches assets but not the SPA fallback page or errors", async () => {
    const w = worker();
    await w.run("/assets/ok.js");
    await w.run("/assets/gone.js", { res: new Response("<html>", { headers: { "content-type": "text/html" } }) });
    await w.run("/assets/broken.js", { res: new Response("", { status: 500 }) });
    expect(w.stored).toEqual(["https://foreman.local/assets/ok.js"]);
  });
});

describe("update prompt", () => {
  const fake = (build: string) => {
    const posted: string[] = [];
    const sw = {
      postMessage: (m: { type: string }, ports?: MessagePort[]) => {
        posted.push(m.type);
        ports?.[0].postMessage(build);
      },
    } as unknown as ServiceWorker;
    return { sw, posted };
  };

  it("swaps quietly when the page already runs the new build", async () => {
    const { sw, posted } = fake("b2");
    await offer(sw, "b2");
    expect(posted).toEqual(["BUILD_ID", "SKIP_WAITING"]);
  });

  it("waits for the user when the page is older", async () => {
    const { sw, posted } = fake("b3");
    await offer(sw, "b2");
    expect(posted).toEqual(["BUILD_ID"]);
  });
});

describe("install item", () => {
  let host: HTMLDivElement;
  let root: Root;
  const secure = (v: boolean) => Object.defineProperty(window, "isSecureContext", { value: v, configurable: true });

  beforeEach(() => {
    mem.clear();
    secure(true);
    window.matchMedia = (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    host = document.createElement("div");
    root = createRoot(host);
  });
  afterEach(() => act(() => root.unmount()));

  it("shows the HTTPS note on plain HTTP and nothing where install is unsupported", () => {
    expect(installOffer()).toBeNull();
    secure(false);
    act(() => root.render(<InstallItem />));
    expect(host.textContent).toContain("Needs HTTPS or localhost");
    expect(host.querySelector(".fw-button")).toBeNull();
  });

  it("offers the browser's prompt and stays dismissed", () => {
    initInstallCapture();
    const event = new Event("beforeinstallprompt", { cancelable: true });
    act(() => root.render(<InstallItem />));
    act(() => void window.dispatchEvent(event));
    expect(event.defaultPrevented).toBe(true);
    expect(host.querySelector(".fw-button")?.textContent).toBe("Install");
    act(() => (host.querySelector(".pwa-install__dismiss") as HTMLButtonElement).click());
    expect(host.textContent).toBe("");
    expect(mem.get(DISMISS_KEY)).toBe("1");
    expect(installOffer()).toBeNull();
  });
});
