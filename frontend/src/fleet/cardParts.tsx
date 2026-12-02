/** Printer card pieces shared by the phone Fleet grid and the desktop cockpit. */
import { api, type PrinterWithStatus } from "../api/client";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import type { MenuItem, Tone } from "../ui";

export function fwLabel(fw: string): string {
  return fw.toUpperCase();
}

/** Ensure a URL has a protocol prefix (bare IPs become http://). */
export function ensureProtocol(url: string): string {
  return /^https?:\/\//i.test(url) ? url : `http://${url}`;
}

export interface ChipData {
  hex: string | undefined;
  label: string;
  empty: boolean;
}

export function statusTone(state: string): Tone {
  switch (state) {
    case "printing": return "info";
    case "paused":   return "warn";
    case "error":    return "bad";
    case "offline":  return "off";
    default:         return "ok";
  }
}

export function statusSymbol(state: string): string {
  switch (state) {
    case "printing": return "▶";
    case "paused":   return "‖";
    case "error":    return "✖";
    case "offline":  return "○";
    default:         return "●";
  }
}

export function statusWord(state: string): string {
  switch (state) {
    case "printing": return "Printing";
    case "paused":   return "Paused";
    case "error":    return "Error";
    case "offline":  return "Offline";
    default:         return "Idle";
  }
}

export function tempsLine(status: PrinterStatus | null | undefined): string {
  if (!status) return "—";
  const parts: string[] = [];
  if (status.nozzle) {
    const t = status.nozzle.target > 0 ? ` / ${status.nozzle.target.toFixed(0)}` : "";
    parts.push(`Nozzle ${status.nozzle.actual.toFixed(0)}${t} °C`);
  }
  if (status.bed) {
    const t = status.bed.target > 0 ? ` / ${status.bed.target.toFixed(0)}` : "";
    parts.push(`Bed ${status.bed.actual.toFixed(0)}${t} °C`);
  }
  return parts.length > 0 ? parts.join(" · ") : "—";
}

export function amsChips(status: PrinterStatus | null | undefined, fw: string, slots: LoadedSlot[] = []): ChipData[] {
  // Klipper: Moonraker's active spool (task 4.1).
  const klipper = slots.filter((s) => s.spool_id != null || s.writable);
  if (fw !== "bambu" && klipper.length) {
    return klipper.map((s) => ({
      hex: s.spool?.color_hex ? `#${s.spool.color_hex}` : undefined,
      label: s.spool
        ? `${s.label} #${s.spool.id} ${s.spool.material ?? ""} ${Math.round(s.spool.remaining_weight ?? 0)} g`.replace(/\s+/g, " ")
        : s.spool_id != null
          ? `${s.label} #${s.spool_id}`
          : `${s.label} no spool`,
      empty: !s.spool?.color_hex,
    }));
  }
  if (!status) return [];
  if (fw === "bambu" && status.ams_trays && status.ams_trays.length > 0) {
    return status.ams_trays
      .filter((t) => t.slot < 254)
      .map((t, i) => ({
        hex: t.color ? `#${t.color}` : undefined,
        label: `AMS${i + 1} ${t.material ?? "?"}`,
        empty: !t.color,
      }));
  }
  return [];
}

/** The card's ⋯ menu. Pause / Resume only where the printer allows print control. */
export function printerMenuItems(
  printer: PrinterWithStatus,
  state: string,
  slots: LoadedSlot[],
  onOpenPage: () => void,
  onLoadSpool: () => void,
): MenuItem[] {
  const noControl = printer.control_unsupported ?? null;
  const paused = state === "paused";
  const canLoad = slots.some((s) => s.writable);
  const canControl = printer.capabilities.print_control;
  return [
    { label: "Open printer page", onSelect: onOpenPage },
    ...((state === "printing" || paused) && canControl
      ? [
          {
            label: paused ? "Resume" : "Pause",
            onSelect: () =>
              void api.sendCommand(printer.id, paused ? "resume" : "pause").catch((e) => console.error(`${printer.name}:`, e)),
          },
        ]
      : []),
    ...(noControl ? [{ label: noControl, heading: true }] : []),
    ...(canLoad ? [{ label: "Load spool…", onSelect: onLoadSpool }] : []),
    ...(printer.primary_url
      ? [
          {
            label: (
              <>
                Open native UI
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="square" aria-hidden="true">
                  <path d="M14 4h6v6M20 4l-9 9M18 14v6H4V6h6" />
                </svg>
              </>
            ),
            onSelect: () => window.open(ensureProtocol(printer.primary_url!), "_blank", "noopener,noreferrer"),
          },
        ]
      : []),
  ];
}

export const MenuDots = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
    <circle cx="5" cy="12" r="2" />
    <circle cx="12" cy="12" r="2" />
    <circle cx="19" cy="12" r="2" />
  </svg>
);
