import { getCurrentWindow } from "@tauri-apps/api/window";
import type { MouseEvent as ReactMouseEvent } from "react";

/** True only when running inside the Tauri shell. */
export const IS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Anything under the pointer that has its own click behaviour; the bar must not drag from these. */
export const NO_DRAG = "button, a, input, select, textarea, label, [role='tab'], [role='menu'], [role='menuitem'],[contenteditable='true'], [data-no-drag]";

/**
 * Title bar mousedown, for the whole bar (Tauri only).
 *
 * One handler on the bar instead of `data-tauri-drag-region`: that attribute only
 * drags when the pressed element is the tagged one itself, so every child was a dead
 * spot, and combined with our own call it started the drag twice. On Wayland the
 * move has to begin inside the mousedown (the compositor checks the input serial),
 * so we call startDragging() here and toggle maximize on the second press, because
 * once the compositor has the pointer the webview may never see a dblclick.
 */
export function onTitleBarMouseDown(e: ReactMouseEvent<HTMLElement>): void {
  if (!IS_TAURI || e.button !== 0) return;
  if (e.target instanceof Element && e.target.closest(NO_DRAG)) return;
  e.preventDefault();
  const win = getCurrentWindow();
  if (e.detail >= 2) {
    void win.toggleMaximize();
  } else {
    void win.startDragging();
  }
}
