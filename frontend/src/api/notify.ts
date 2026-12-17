/** Notification rules per printer (Notification Centre). */
import { request } from "./client";
import type { Category } from "./types/Category";
import type { Level } from "./types/Level";
import type { NotifyOverview } from "./types/NotifyOverview";
import type { Preset } from "./types/Preset";
import type { PrinterNotify } from "./types/PrinterNotify";

export type { Category, Level, NotifyOverview, Preset, PrinterNotify };

export const notifyApi = {
  overview: () => request<NotifyOverview>("GET", "/api/notifications"),
  get: (printerId: number) => request<PrinterNotify>("GET", `/api/printers/${printerId}/notifications`),
  setPreset: (printerId: number, preset: Preset) =>
    request<PrinterNotify>("PUT", `/api/printers/${printerId}/notifications`, { preset, levels: null }),
  setLevel: (printerId: number, category: Category, level: Level) =>
    request<PrinterNotify>("PUT", `/api/printers/${printerId}/notifications`, {
      preset: null,
      levels: { [category]: level },
    }),
};
