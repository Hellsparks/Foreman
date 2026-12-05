/**
 * Shared by the load panel (LoadSpoolPanel) and the printer Spools tab: guard
 * tags, candidate search and the one-line slot summary. A plain module, so the
 * component files keep exporting only components (Vite Fast Refresh).
 */
import type { GuardWarning, LoadCandidate, LoadedSlot } from "../api/spools";

export type Tone = "ok" | "warn" | "bad";

const SHORT: Record<GuardWarning["code"], string> = {
  material: "Material",
  abrasive: "Abrasive",
  low_remaining: "Low",
  tray_mismatch: "Tray differs",
  loaded_elsewhere: "In use",
  archived: "Archived",
};

export function tagOf(ws: GuardWarning[]): { tone: Tone; text: string } {
  const block = ws.find((w) => w.severity === "block");
  if (block) return { tone: "bad", text: `✖ ${SHORT[block.code]}` };
  if (ws.length) return { tone: "warn", text: `⚠ ${SHORT[ws[0].code]}` };
  return { tone: "ok", text: "✓ OK" };
}

export function matches(c: LoadCandidate, q: string): boolean {
  const s = c.spool;
  const hay = [
    `#${s.id}`,
    s.name,
    s.vendor,
    s.material,
    s.modifier,
    s.location,
    s.color_hex,
    ...s.multi_color_hexes,
    ...c.loaded.map((l) => l.printer_name),
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
  return q
    .toLowerCase()
    .replace(/#(?=[0-9a-f]{6})/g, "")
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

export function slotLine(s: LoadedSlot): string {
  if (s.spool) return `#${s.spool.id} ${s.spool.name}`;
  if (s.spool_id != null) return `Spool #${s.spool_id} (not in Spoolman)`;
  if (s.tray) return `${s.tray.material ?? "?"}${s.tray.remaining != null ? ` · ${s.tray.remaining}%` : ""}`;
  return "Empty";
}
