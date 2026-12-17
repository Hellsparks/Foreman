/** A person's own Printables sign-in (doc 24 W6b). The token goes to the server once
 *  and is never sent back; without one, Printables in the Models tab is browse-only. */
import { invoke } from "@tauri-apps/api/core";
import { IS_TAURI } from "../shell/window";
import { request } from "./client";
import type { PrintablesStatus } from "./types/PrintablesStatus";

export type { PrintablesStatus };

const base = "/api/me/printables";

/** Where to find the token for the paste fallback (web and phone). */
export const PASTE_STEPS: readonly string[] = [
  "On a computer, sign in at printables.com.",
  "Open the browser's developer tools (F12) → Application (Chrome, Edge) or Storage (Firefox) → Cookies → https://www.printables.com.",
  "Copy the value of the cookie auth.access_token and paste it here.",
  "It lasts as long as that sign-in on printables.com; Foreman tells you when to do this again.",
];

export const printablesApi = {
  status: () => request<PrintablesStatus>("GET", base),
  /** Checked with Printables before it is kept. */
  save: (token: string) => request<PrintablesStatus>("PUT", base, { token }),
  signOut: () => request<void>("DELETE", base),
  /** Desktop app only: the sign-in window. */
  windowAvailable: IS_TAURI,
  /** Open printables.com's own login in a private window; the person signs in there.
   *  Resolves to the saved status, or `null` when they closed the window. */
  signInWithWindow: async (): Promise<PrintablesStatus | null> => {
    const token = await invoke<string | null>("printables_sign_in");
    return token ? printablesApi.save(token) : null;
  },
};
