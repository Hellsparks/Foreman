/**
 * Registers the app-shell service worker and reports when a newer build is
 * waiting. Off in the desktop app, in dev, and where the browser has no service
 * workers (plain HTTP on anything but localhost).
 */
import { useSyncExternalStore } from "react";
import { IS_TAURI } from "../shell/window/titleBar";

let waiting: ServiceWorker | null = null;
let reloading = false;
const subs = new Set<() => void>();

function setWaiting(next: ServiceWorker | null) {
  waiting = next;
  subs.forEach((f) => f());
}

export function useUpdateReady(): boolean {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => waiting !== null,
  );
}

export function dismissUpdate(): void {
  setWaiting(null);
}

export function reloadToUpdate(): void {
  if (!waiting) return;
  reloading = true;
  waiting.postMessage({ type: "SKIP_WAITING" });
}

function buildOf(worker: ServiceWorker): Promise<string | null> {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    channel.port1.onmessage = (e) => resolve(e.data as string);
    setTimeout(() => resolve(null), 2000);
    worker.postMessage({ type: "BUILD_ID" }, [channel.port2]);
  });
}

/** A page loaded after the new build shipped already runs it: swap quietly. */
export async function offer(worker: ServiceWorker, pageBuild: string): Promise<void> {
  if ((await buildOf(worker)) === pageBuild) worker.postMessage({ type: "SKIP_WAITING" });
  else setWaiting(worker);
}

export function canRegister(): boolean {
  return !IS_TAURI && import.meta.env.PROD && "serviceWorker" in navigator && window.isSecureContext;
}

export async function registerServiceWorker(): Promise<void> {
  if (!canRegister()) return;
  const sw = navigator.serviceWorker;
  sw.addEventListener("controllerchange", () => {
    if (reloading) window.location.reload();
  });
  try {
    const reg = await sw.register("/sw.js", { updateViaCache: "none" });
    // With no controller this is the first install, not an update.
    const found = (worker: ServiceWorker | null) => {
      if (worker && sw.controller) void offer(worker, __BUILD_ID__);
    };
    found(reg.waiting);
    reg.addEventListener("updatefound", () => {
      const next = reg.installing;
      next?.addEventListener("statechange", () => {
        if (next.state === "installed") found(next);
      });
    });
    const check = () => {
      if (document.visibilityState === "visible") reg.update().catch(() => {});
    };
    document.addEventListener("visibilitychange", check);
    window.setInterval(check, 60 * 60 * 1000);
  } catch (e) {
    console.warn("service worker not registered", e);
  }
}
