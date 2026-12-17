/** Saved skins: theme files with their custom CSS, kept on the server (api/themes.rs). */
import { request } from "./client";
import type { SavedSkin } from "./types/SavedSkin";

export type { SavedSkin };

export const themesApi = {
  list: () => request<SavedSkin[]>("GET", "/api/themes"),
  create: (theme: object) => request<SavedSkin>("POST", "/api/themes", theme),
  replace: (id: string, theme: object) => request<SavedSkin>("PUT", `/api/themes/${encodeURIComponent(id)}`, theme),
  remove: (id: string) => request<void>("DELETE", `/api/themes/${encodeURIComponent(id)}`),
};
