/**
 * Phone: every detail view over a list goes back the same way (doc 06).
 *  - A swipe left or right, over 60 px and mostly sideways.
 *  - The browser's back button / Android back gesture.
 * `useSheetDismiss` for a sheet or panel, `useSwipeBack` for a detail page.
 */
import { useEffect, useId, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { usePhone } from "../hooks/useMediaQuery";

/** Sideways travel that closes the view. */
const SWIPE = 60;
/** The slide-out, before the view is told to close. */
const LEAVE_MS = 180;
/** Things with a drag of their own: a swipe never starts on them. */
const OWN_DRAG = 'canvas, iframe, input, textarea, select, [role="slider"], [draggable="true"], .xterm';

/** Whether `el`, or a parent up to `root`, scrolls sideways itself. */
function scrollsSideways(el: Element, root: Element): boolean {
  for (let n: Element | null = el; n && n !== root; n = n.parentElement) {
    if (n.scrollWidth > n.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(n).overflowX)) return true;
  }
  return false;
}

function useSideSwipe(active: boolean, onSwipe: () => void) {
  const swiped = useRef(onSwipe);
  swiped.current = onSwipe;
  const [leaving, setLeaving] = useState<"left" | "right">();
  useEffect(() => {
    if (active) setLeaving(undefined);
  }, [active]);

  // Listeners on the box itself: pages portal their content into panels, and
  // React's events would follow the component tree instead of the screen.
  const [box, setBox] = useState<HTMLElement | null>(null);
  useEffect(() => {
    if (!active || !box) return;
    let from: { x: number; y: number } | null = null;
    const start = (e: TouchEvent) => {
      const el = e.target as Element;
      // A dialog inside the view handles itself.
      const inner = el.closest('[role="dialog"]');
      // `data-swipe-through`: a text box that wraps has no sideways drag of its own.
      const drags = el.closest(OWN_DRAG) && !el.closest("[data-swipe-through]");
      const own = e.touches.length !== 1 || drags || (inner && inner !== box && box.contains(inner)) || scrollsSideways(el, box);
      from = own ? null : { x: e.touches[0].clientX, y: e.touches[0].clientY };
    };
    // Keep a sideways swipe from the browser: as a fling it would swallow the
    // next tap. Up and down stays the browser's, for scrolling.
    const move = (e: TouchEvent) => {
      if (!from || !e.cancelable) return;
      const dx = Math.abs(e.touches[0].clientX - from.x);
      const dy = Math.abs(e.touches[0].clientY - from.y);
      if (dx > 8 && dx >= dy * 1.5) e.preventDefault();
    };
    const end = (e: TouchEvent) => {
      const at = from;
      from = null;
      if (!at) return;
      const dx = e.changedTouches[0].clientX - at.x;
      const dy = e.changedTouches[0].clientY - at.y;
      // Clearly sideways, so scrolling stays scrolling.
      if (Math.abs(dx) <= SWIPE || Math.abs(dx) < Math.abs(dy) * 1.5) return;
      setLeaving(dx > 0 ? "right" : "left");
      window.setTimeout(() => swiped.current(), LEAVE_MS);
    };
    box.addEventListener("touchstart", start, { passive: true });
    box.addEventListener("touchmove", move, { passive: false });
    box.addEventListener("touchend", end);
    return () => {
      box.removeEventListener("touchmove", move);
      box.removeEventListener("touchstart", start);
      box.removeEventListener("touchend", end);
    };
  }, [active, box]);

  return { ref: setBox, "data-leaving": leaving };
}

/** A sheet or panel over a list. Spread the result on its box. */
export function useSheetDismiss(active: boolean, onClose: () => void) {
  const close = useRef(onClose);
  close.current = onClose;
  const mark = useId();
  const live = useRef(false);

  // While open the view holds a history entry of its own, so "back" closes it.
  // Stacked views (a viewer over a file) close one at a time.
  useEffect(() => {
    if (!active) return;
    live.current = true;
    if (history.state?.fwSheet !== mark) history.pushState({ ...history.state, fwSheet: mark, fwUnder: history.state?.fwSheet }, "");
    const onPop = () => {
      const now = history.state;
      if (now?.fwSheet !== mark && now?.fwUnder !== mark) close.current();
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

  return useSideSwipe(active, onClose);
}

/** A detail page: swipe goes back to where it was opened from, else to `list`. */
export function useSwipeBack(list: string) {
  const phone = usePhone();
  const navigate = useNavigate();
  // "Back" is the browser's own here: the page is a route.
  return useSideSwipe(phone, () => {
    if ((history.state?.idx ?? 0) > 0) navigate(-1);
    else navigate(list);
  });
}
