/** A person's own Printables sign-in (doc 24 W6b), optional. The token goes to the
 *  server once and is never sent back. Without one, the desktop app imports through a
 *  Printables window where the person presses Download (W6d); web and phone browse. */
import { invoke } from "@tauri-apps/api/core";
import { IS_TAURI } from "../shell/window";
import { request } from "./client";
import type { ModelHandImport } from "./types/ModelHandImport";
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
  /** Desktop app only, no sign-in needed (doc 24 W6d): open the model's page on
   *  printables.com in its own window; the person presses Download there. Resolves to
   *  the files they downloaded, or `[]` when they closed the window without one. */
  downloadWithWindow: async (modelId: string): Promise<File[]> => {
    const paths = await invoke<string[]>("printables_download", { modelId });
    const files: File[] = [];
    for (const path of paths) {
      const bytes = await invoke<ArrayBuffer>("printables_take", { path });
      const name = path.split(/[\\/]/).pop() || "printables-file";
      files.push(new File([bytes], name));
    }
    return files;
  },
  /** Put files downloaded by hand from a Printables model into the Library, with the
   *  model's source and licence; a "Download all" zip is unpacked. */
  handImport: (modelId: string, files: File[]) => {
    const f = new FormData();
    for (const file of files) f.append("file", file, file.name);
    return request<ModelHandImport>("POST", `/api/models-web/printables/hand-import?model_id=${encodeURIComponent(modelId)}`, undefined, f);
  },
};
