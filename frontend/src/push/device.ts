/** This browser's side of Web Push: can it, is it on, turn it on and off. */
import { pushApi, type PushDevice } from "../api/push";
import { isIos, standalone } from "../pwa/install";
import { IS_TAURI } from "../shell/window";

export type Support = "ready" | "desktop-app" | "insecure" | "ios-install" | "denied" | "unsupported";

export function support(): Support {
  if (IS_TAURI) return "desktop-app";
  if (window.isSecureContext === false) return "insecure";
  if (!("serviceWorker" in navigator) || !("PushManager" in window) || !("Notification" in window)) {
    // iOS only offers push to an app on the Home Screen.
    return isIos() && !standalone() ? "ios-install" : "unsupported";
  }
  return Notification.permission === "denied" ? "denied" : "ready";
}

export function deviceLabel(ua = navigator.userAgent, touchPoints = navigator.maxTouchPoints): string {
  const system = /iPhone/.test(ua)
    ? "iPhone"
    : // iPadOS says it is a Mac; Macs have no touch screen.
      /iPad/.test(ua) || (/Macintosh/.test(ua) && touchPoints > 1)
      ? "iPad"
      : /Android/.test(ua)
        ? "Android"
        : /Windows/.test(ua)
          ? "Windows"
          : /Macintosh/.test(ua)
            ? "Mac"
            : /Linux/.test(ua)
              ? "Linux"
              : "Device";
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "";
  return browser ? `${system} · ${browser}` : system;
}

const toBytes = (b64url: string) =>
  Uint8Array.from(atob(b64url.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

const toB64url = (buf: ArrayBuffer | null) =>
  buf ? btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "") : "";

async function registration(): Promise<ServiceWorkerRegistration | null> {
  return (await navigator.serviceWorker.getRegistration()) ?? null;
}

/** The endpoint this browser is subscribed with, if any. */
export async function currentEndpoint(): Promise<string | null> {
  if (support() !== "ready") return null;
  const sub = await (await registration())?.pushManager.getSubscription();
  return sub?.endpoint ?? null;
}

/** Call straight from a tap: iOS only asks for permission then. */
export async function enable(publicKey: string): Promise<PushDevice> {
  const permission = await Notification.requestPermission();
  if (permission !== "granted") throw new Error("Notifications were not allowed.");
  const reg = await registration();
  if (!reg) throw new Error("The app's service worker is not running. Reload the page and try again.");
  const key = toBytes(publicKey);
  let sub = await reg.pushManager.getSubscription();
  // Made for another server key (a reinstalled server): it would never deliver.
  if (sub && toB64url(sub.options.applicationServerKey) !== publicKey) {
    await sub.unsubscribe();
    sub = null;
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  return pushApi.subscribe({
    endpoint: sub.endpoint,
    p256dh: toB64url(sub.getKey("p256dh")),
    auth: toB64url(sub.getKey("auth")),
    origin: window.location.origin,
    label: deviceLabel(),
  });
}

/** Forget a device on the server, and unsubscribe this browser if it is that one. */
export async function disable(device: PushDevice): Promise<void> {
  if (device.endpoint === (await currentEndpoint())) {
    await (await (await registration())?.pushManager.getSubscription())?.unsubscribe();
  }
  await pushApi.remove(device.id);
}
