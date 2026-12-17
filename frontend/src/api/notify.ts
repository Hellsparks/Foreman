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
  /** Put back a whole set of levels (Undo). */
  setLevels: (printerId: number, levels: PrinterNotify["levels"]) =>
    request<PrinterNotify>("PUT", `/api/printers/${printerId}/notifications`, { preset: null, levels }),
};

export const CATEGORY_LABELS: Record<Category, string> = {
  print_done: "Print done",
  error: "Errors",
  waiting: "Waiting for you",
  runout: "Runout",
  offline: "Offline",
  filament: "Filament & AMS",
  maintenance: "Maintenance",
};

export const LEVEL_LABELS: Record<Level, string> = { off: "Off", inbox: "Inbox", push: "Push" };
export const LEVEL_SYMBOLS: Record<Level, string> = { off: "○", inbox: "▢", push: "●" };
export const NEXT_LEVEL: Record<Level, Level> = { off: "inbox", inbox: "push", push: "off" };

export const PRESET_LABELS: Record<Preset, string> = { full: "Full", watch_only: "Watch only", silent: "Silent" };

/** The category an Attention kind belongs to (mirrors foreman_core::notify); null = always shown. */
export function categoryOf(kind: string): Category | null {
  if (kind === "print_finished") return "print_done";
  if (kind === "error" || kind === "hms") return "error";
  if (kind === "waiting") return "waiting";
  if (kind === "runout") return "runout";
  if (kind === "offline" || kind === "path_switched") return "offline";
  if (kind.startsWith("ams_") || kind.startsWith("usage_")) return "filament";
  if (kind.startsWith("maintenance:")) return "maintenance";
  return null;
}
