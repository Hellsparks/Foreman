import { useEffect, useId, useRef, useState, type TouchEvent } from "react";

/** Sideways travel that closes the sheet. */
const SWIPE = 60;
/** The slide-out, before the sheet is told to close. */
const LEAVE_MS = 180;
/** Things with a drag of their own. */
const OWN_DRAG = 'canvas, input, textarea, select, [role="slider"]';

/**
 * Phone: a full-screen sheet goes back to the list with a swipe left or right,
 * or with the browser's back button / Android back gesture.
 */
export function useSheetDismiss(active: boolean, onClose: () => void) {
  const close = useRef(onClose);
  close.current = onClose;
  const mark = useId();
  const live = useRef(false);
  const from = useRef<{ x: number; y: number } | null>(null);
  const [leaving, setLeaving] = useState<"left" | "right">();

  // While open the sheet holds a history entry of its own, so "back" closes it.
  useEffect(() => {
    if (!active) return;
    setLeaving(undefined);
    live.current = true;
    if (history.state?.fwSheet !== mark) history.pushState({ ...history.state, fwSheet: mark }, "");
    const onPop = () => {
      if (history.state?.fwSheet !== mark) close.current();
    };
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      live.current = false;
      // Closed another way: drop that entry, unless a navigation already moved on.
      window.setTimeout(() => {
        if (!live.current && history.state?.fwSheet === mark) history.back();
      });
    };
  }, [active, mark]);

  if (!active) return { "data-leaving": leaving };
  return {
    "data-leaving": leaving,
    onTouchStart: (e: TouchEvent) => {
      const el = e.target as Element;
      const own = !e.currentTarget.contains(el) || el.closest(OWN_DRAG) || e.touches.length !== 1;
      from.current = own ? null : { x: e.touches[0].clientX, y: e.touches[0].clientY };
    },
    onTouchEnd: (e: TouchEvent) => {
      const at = from.current;
      from.current = null;
      if (!at) return;
      const dx = e.changedTouches[0].clientX - at.x;
      const dy = e.changedTouches[0].clientY - at.y;
      // Clearly sideways, so scrolling the sheet stays scrolling.
      if (Math.abs(dx) <= SWIPE || Math.abs(dx) < Math.abs(dy) * 1.5) return;
      setLeaving(dx > 0 ? "right" : "left");
      window.setTimeout(() => close.current(), LEAVE_MS);
    },
  };
}
