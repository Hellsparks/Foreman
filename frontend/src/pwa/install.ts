/** Install-to-home-screen state: the browser's prompt, captured early, and the dismissal. */
import { useSyncExternalStore } from "react";
import { IS_TAURI } from "../shell/window/titleBar";

/** Chromium's `beforeinstallprompt`, which TypeScript's DOM types lack. */
export interface InstallPromptEvent extends Event {
  prompt(): Promise<void>;
  userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}

export const DISMISS_KEY = "foreman-install-dismissed";

/** What Settings offers: the browser's own prompt, iOS instructions, the HTTPS note, or nothing. */
export type InstallOffer = "prompt" | "ios" | "insecure" | null;

let prompt: InstallPromptEvent | null = null;
let installed = false;
let dismissed = false;
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());

export function initInstallCapture(): void {
  if (IS_TAURI) return;
  window.addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault(); // no browser popup; Settings offers it instead
    prompt = e as InstallPromptEvent;
    changed();
  });
  window.addEventListener("appinstalled", () => {
    installed = true;
    prompt = null;
    changed();
  });
}

export const standalone = () =>
  window.matchMedia?.("(display-mode: standalone)").matches === true ||
  (navigator as Navigator & { standalone?: boolean }).standalone === true;

export const isIos = () =>
  /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

export function installOffer(): InstallOffer {
  if (IS_TAURI || installed || dismissed || standalone()) return null;
  if (window.localStorage?.getItem(DISMISS_KEY)) return null;
  if (prompt) return "prompt";
  if (window.isSecureContext === false) return "insecure";
  return isIos() ? "ios" : null;
}

export function useInstallOffer(): InstallOffer {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    installOffer,
  );
}

export async function promptInstall(): Promise<void> {
  const p = prompt;
  if (!p) return;
  prompt = null; // a prompt event can be used once
  await p.prompt();
  await p.userChoice;
  changed();
}

export function dismissInstall(): void {
  dismissed = true;
  localStorage.setItem(DISMISS_KEY, "1");
  changed();
}
