import { useRef, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";

/** Upward travel that counts as a swipe. */
const SWIPE = 24;
/** Press time that counts as a long press. */
const HOLD_MS = 500;

/**
 * Handlers for a bottom-bar button: swipe up, long-press, context menu or ↑
 * opens its sheet; a plain tap stays the button's own.
 */
export function useSheetGesture<K extends string>(open: (key: K) => void) {
  const start = useRef<{ x: number; y: number; timer: number } | null>(null);
  // The gesture opened the sheet, so the click that may follow is not a tap.
  const fired = useRef(false);

  const cancel = () => {
    if (start.current) window.clearTimeout(start.current.timer);
    start.current = null;
  };
  // The finger is still down when the sheet appears under it: the click its
  // release makes would land on an entry there.
  const swallowClick = () => {
    const stop = (e: Event) => {
      e.preventDefault();
      e.stopPropagation();
      window.removeEventListener("click", stop, true);
    };
    const lifted = () => {
      window.removeEventListener("pointerup", lifted, true);
      window.removeEventListener("pointercancel", lifted, true);
      window.setTimeout(() => window.removeEventListener("click", stop, true), 100);
    };
    window.addEventListener("click", stop, true);
    window.addEventListener("pointerup", lifted, true);
    window.addEventListener("pointercancel", lifted, true);
  };
  const fire = (key: K) => {
    if (start.current) swallowClick();
    cancel();
    fired.current = true;
    open(key);
  };

  return (key: K) => ({
    "aria-keyshortcuts": "ArrowUp",
    draggable: false,
    onPointerDown: (e: PointerEvent) => {
      if (e.button !== 0) return;
      cancel();
      fired.current = false;
      start.current = { x: e.clientX, y: e.clientY, timer: window.setTimeout(() => fire(key), HOLD_MS) };
      // A mouse swipe leaves the 56 px button before it has travelled far enough.
      e.currentTarget.setPointerCapture?.(e.pointerId);
    },
    onPointerMove: (e: PointerEvent) => {
      const s = start.current;
      if (!s) return;
      const up = s.y - e.clientY;
      const side = Math.abs(e.clientX - s.x);
      if (up > SWIPE && up > side) fire(key);
      else if (side > SWIPE || -up > SWIPE) cancel();
    },
    onPointerUp: cancel,
    onPointerCancel: cancel,
    onContextMenu: (e: MouseEvent) => {
      e.preventDefault();
      if (!fired.current) fire(key);
    },
    onKeyDown: (e: KeyboardEvent) => {
      fired.current = false;
      if (e.key === "ArrowUp") {
        e.preventDefault();
        fire(key);
      }
    },
    onClickCapture: (e: MouseEvent) => {
      if (!fired.current) return;
      fired.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  });
}
