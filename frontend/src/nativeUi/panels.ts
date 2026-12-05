/**
 * Browser overlay panels for printer web UIs: one per printer, newest on top.
 * Pure functions so the one-panel-per-printer rule is testable.
 */

/** What to open (from the printer list's `native_ui`). */
export interface NativeUiTarget {
  printerId: number;
  printerName: string;
  /** "Mainsail" / "Fluidd" / "OctoPrint". */
  kind: string;
  url: string;
  /** The web UI allows framing (OctoPrint doesn't by default). */
  frameable?: boolean;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Panel extends NativeUiTarget, Rect {
  maximized: boolean;
  /** Stacking order; the highest is in front. */
  order: number;
}

export const MIN_W = 420;
export const MIN_H = 280;
const STORE_KEY = (id: number) => `fw-native-ui-${id}`;

/** Open the printer's panel, or bring its open one to the front (never a second one). */
export function openOrFocus(panels: Panel[], t: NativeUiTarget, place: () => Rect & { maximized?: boolean }): Panel[] {
  const top = panels.reduce((m, p) => Math.max(m, p.order), 0) + 1;
  const open = panels.find((p) => p.printerId === t.printerId);
  if (open) return panels.map((p) => (p === open ? { ...p, ...t, order: top } : p));
  const r = place();
  return [...panels, { ...t, x: r.x, y: r.y, w: r.w, h: r.h, maximized: r.maximized ?? false, order: top }];
}

export function focusPanel(panels: Panel[], printerId: number): Panel[] {
  const top = panels.reduce((m, p) => Math.max(m, p.order), 0);
  const p = panels.find((x) => x.printerId === printerId);
  if (!p || p.order === top) return panels;
  return panels.map((x) => (x === p ? { ...x, order: top + 1 } : x));
}

export function closePanel(panels: Panel[], printerId: number): Panel[] {
  return panels.filter((p) => p.printerId !== printerId);
}

export function updatePanel(panels: Panel[], printerId: number, patch: Partial<Rect & { maximized: boolean }>): Panel[] {
  return panels.map((p) => (p.printerId === printerId ? { ...p, ...patch } : p));
}

/** Keep at least the title bar reachable inside a viewport of `vw`×`vh`. */
export function clampRect(r: Rect, vw: number, vh: number, barH = 40): Rect {
  const w = Math.max(MIN_W, Math.min(r.w, vw));
  const h = Math.max(MIN_H, Math.min(r.h, vh));
  const x = Math.min(Math.max(r.x, 80 - w), vw - 80);
  const y = Math.min(Math.max(r.y, 0), vh - barH);
  return { x, y, w, h };
}

/** Saved place of a printer's panel (localStorage), or a default cascade. */
export function placeFor(printerId: number, openCount: number, vw: number, vh: number): Rect & { maximized: boolean } {
  try {
    const raw = localStorage.getItem(STORE_KEY(printerId));
    if (raw) {
      const s = JSON.parse(raw) as Rect & { maximized?: boolean };
      if ([s.x, s.y, s.w, s.h].every((n) => typeof n === "number")) {
        return { ...clampRect(s, vw, vh), maximized: !!s.maximized };
      }
    }
  } catch {
    /* unreadable: use the default */
  }
  const w = Math.min(1200, Math.round(vw * 0.8));
  const h = Math.min(820, Math.round(vh * 0.8));
  const step = 32 * (openCount % 6);
  return { ...clampRect({ x: Math.round((vw - w) / 2) + step, y: Math.round((vh - h) / 2) + step, w, h }, vw, vh), maximized: false };
}

export function savePlace(p: Panel): void {
  try {
    localStorage.setItem(STORE_KEY(p.printerId), JSON.stringify({ x: p.x, y: p.y, w: p.w, h: p.h, maximized: p.maximized }));
  } catch {
    /* storage full or blocked: not remembered */
  }
}
