/** Printer card pieces shared by the phone Fleet grid and the desktop cockpit. */
import { api, type PrinterWithStatus } from "../api/client";
import { leftLabel, type LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { machineTempsLine } from "../pages/MachineTemps";
import type { MenuItem, Tone } from "../ui";
import { nativeUiTarget } from "../nativeUi/NativeUiHost";
import type { NativeUiTarget } from "../nativeUi/panels";

export function fwLabel(fw: string): string {
  return fw === "marlin_tcp" ? "MARLIN" : fw.toUpperCase();
}

/** Shown while Foreman streams a print line by line (Marlin over TCP): the print
 *  stops if the Foreman server stops. */
export const STREAMED_NOTE = "Streamed by Foreman - keep the server running";

export function streamedNote(status: PrinterStatus | null | undefined): string | null {
  return status?.streamed_by_foreman ? STREAMED_NOTE : null;
}

export interface ChipData {
  hex: string | undefined;
  label: string;
  empty: boolean;
  /** How the spool's use is known: "measured by Klipper", "estimated from progress", … */
  source?: string;
}

/** What a status chip shows: `waiting` while the printer waits for an answer on its
 *  own screen (PrusaLink ATTENTION), `connecting` until its first report (no status yet;
 *  logic treats that as offline). Logic keeps using `state` (paused / idle). */
export function chipState(state: string, status: PrinterStatus | null | undefined): string {
  if (!status && state === "offline") return "connecting";
  return status?.waiting_at_printer && state !== "offline" ? "waiting" : state;
}

export function statusTone(state: string): Tone {
  switch (state) {
    case "printing": return "info";
    case "paused":   return "warn";
    case "waiting":  return "warn";
    case "error":    return "bad";
    case "connecting":
    case "offline":  return "off";
    default:         return "ok";
  }
}

export function statusSymbol(state: string): string {
  switch (state) {
    case "printing": return "▶";
    case "paused":   return "‖";
    case "waiting":  return "!";
    case "error":    return "✖";
    case "connecting":
    case "offline":  return "○";
    default:         return "●";
  }
}

export function statusWord(state: string): string {
  switch (state) {
    case "printing": return "Printing";
    case "paused":   return "Paused";
    case "waiting":  return "Waiting at the printer";
    case "error":    return "Error";
    case "connecting": return "Connecting";
    case "offline":  return "Offline";
    default:         return "Idle";
  }
}

export function tempsLine(status: PrinterStatus | null | undefined): string {
  if (!status) return "—";
  const parts: string[] = [];
  // A multi-nozzle printer lists every nozzle in machineTempsLine instead.
  if (status.nozzle && !(status.machine && status.machine.nozzles.length > 1)) {
    const t = status.nozzle.target > 0 ? ` / ${status.nozzle.target.toFixed(0)}` : "";
    parts.push(`Nozzle ${status.nozzle.actual.toFixed(0)}${t} °C`);
  }
  if (status.bed) {
    const t = status.bed.target > 0 ? ` / ${status.bed.target.toFixed(0)}` : "";
    parts.push(`Bed ${status.bed.actual.toFixed(0)}${t} °C`);
  }
  parts.push(...machineTempsLine(status.machine));
  return parts.length > 0 ? parts.join(" · ") : "—";
}

export function amsChips(status: PrinterStatus | null | undefined, fw: string, slots: LoadedSlot[] = []): ChipData[] {
  // Klipper: Moonraker's active spool (task 4.1).
  const klipper = slots.filter((s) => s.spool_id != null || s.writable);
  if (fw !== "bambu" && klipper.length) {
    return klipper.map((s) => ({
      hex: s.spool?.color_hex ? `#${s.spool.color_hex}` : undefined,
      label: s.spool
        ? `${s.label} #${s.spool.id} ${s.spool.material ?? ""} ${leftLabel({ ...s.spool, remaining_weight: s.spool.remaining_weight ?? 0 })}`.replace(/\s+/g, " ")
        : s.spool_id != null
          ? `${s.label} #${s.spool_id}`
          : `${s.label} no spool`,
      empty: !s.spool?.color_hex,
      source: s.spool ? s.usage_label ?? undefined : undefined,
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
  onOpenNativeUi: (t: NativeUiTarget) => void,
  /** Doc 22: without `print.control_own` Pause/Resume shows locked. */
  mayControl = true,
): MenuItem[] {
  const webUi = nativeUiTarget(printer);
  const noControl = printer.control_unsupported ?? null;
  const paused = state === "paused";
  const canLoad = slots.some((s) => s.writable);
  const canControl = printer.capabilities.print_control;
  return [
    { label: "Open printer page", onSelect: onOpenPage },
    ...((state === "printing" || paused) && canControl
      ? [
          {
            label: mayControl ? (paused ? "Resume" : "Pause") : `${paused ? "Resume" : "Pause"} (needs print control)`,
            disabled: !mayControl,
            onSelect: () =>
              void api.sendCommand(printer.id, paused ? "resume" : "pause").catch((e) => console.error(`${printer.name}:`, e)),
          },
        ]
      : []),
    ...(noControl ? [{ label: noControl, heading: true }] : []),
    ...(canLoad ? [{ label: "Load spool…", onSelect: onLoadSpool }] : []),
    ...(webUi ? [{ label: `Open ${webUi.kind}`, onSelect: () => onOpenNativeUi(webUi) }] : []),
  ];
}

export const MenuDots = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
    <circle cx="5" cy="12" r="2" />
    <circle cx="12" cy="12" r="2" />
    <circle cx="19" cy="12" r="2" />
  </svg>
);
