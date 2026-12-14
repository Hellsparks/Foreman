import { useLayoutEffect, useRef } from "react";
import { useLocation, useNavigationType } from "react-router-dom";

/**
 * Going back to a list puts it where it was: the work area's scroll position is
 * kept per path and restored on "back", once the list has its rows again.
 */
export function useScrollMemory(id: string) {
  const { pathname } = useLocation();
  const type = useNavigationType();
  const kind = useRef(type);
  kind.current = type;
  const saved = useRef(new Map<string, number>());

  // A layout effect, so the old path stops listening before the new page scrolls.
  useLayoutEffect(() => {
    const el = document.getElementById(id);
    if (!el) return;
    const at = kind.current === "POP" ? (saved.current.get(pathname) ?? 0) : 0;
    let timer = 0;
    let tries = 0;
    const restore = () => {
      el.scrollTop = at;
      if (el.scrollTop < at - 1 && tries++ < 40) timer = window.setTimeout(restore, 50);
    };
    if (at) restore();
    const onScroll = () => saved.current.set(pathname, el.scrollTop);
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      window.clearTimeout(timer);
      el.removeEventListener("scroll", onScroll);
    };
  }, [id, pathname]);
}
