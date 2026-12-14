/**
 * A page's side content (doc 06 §2).
 *
 * Desktop: renders its children exactly as before (the existing sidebar or
 * inspector, no wrapper), so desktop layout does not change.
 *  - Left = navigation within the page. On phone it moves into the bottom bar's
 *    sheet (swipe up or long-press on the section's button); nothing on the page.
 *  - Right = details for the selection. Below `overlayQuery` (phone, or 1200 px
 *    for inspectors) it is an overlay panel on the right edge with a grab tab,
 *    vertically centred: tap or drag opens; drag back, backdrop or Escape
 *    closes. The grip is 20 × 64 px in a 44 × 64 px button.
 *    On phone it is a full-screen sheet with no tab; its content has the close,
 *    and a sideways swipe or "back" closes it too.
 */
import { useContext, useEffect, useId, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { PHONE_QUERY, useMediaQuery } from "../hooks/useMediaQuery";
import { NavSlotContext } from "../shell/navSlot";
import { useSheetDismiss } from "./useSheetDismiss";

interface Props {
  side: "left" | "right";
  /** Accessible name of the panel and its tab ("Locations", "Details"). */
  label: string;
  /** Right panels: open state (they follow the selection). */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Show the tab at all (e.g. only while something is selected). Default true. */
  available?: boolean;
  /** Media query below which this is an overlay panel. Default: the phone
   *  breakpoint. Inspectors pass OVERLAY_INSPECTOR_QUERY (side by side from 1200 px). */
  overlayQuery?: string;
  children: ReactNode;
}

/** Pixels a drag must travel to count as a drag (else it is a tap). */
const DRAG = 24;

export default function EdgePanel({ side, label, open = false, onOpenChange, available = true, overlayQuery = PHONE_QUERY, children }: Props) {
  const overlay = useMediaQuery(overlayQuery);
  // Phone: a right panel is a full-screen sheet with its own close button, no tab.
  const full = useMediaQuery(PHONE_QUERY);
  const navSlot = useContext(NavSlotContext);
  const id = useId();
  const tab = useRef<HTMLButtonElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const right = side === "right";
  const dismiss = useSheetDismiss(right && full && open, () => onOpenChange?.(false));

  useEffect(() => {
    if (!right || !overlay || !open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onOpenChange?.(false);
        tab.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [right, overlay, open, onOpenChange]);

  if (!overlay) return <>{children}</>;

  if (!right) {
    // Outside the shell there is no bottom bar: the switcher stays on the page.
    if (!navSlot) return <>{children}</>;
    if (!navSlot.slot) return null;
    return createPortal(
      <div
        className="nav-slot"
        aria-label={label}
        role="group"
        onClick={(e) => {
          if ((e.target as Element).closest('[role="tab"], a[href], [data-panel-close]')) navSlot.close();
        }}
      >
        {children}
      </div>,
      navSlot.slot,
    );
  }

  const onDown = (e: React.PointerEvent) => {
    drag.current = { x: e.clientX, y: e.clientY };
  };
  const onUp = (e: React.PointerEvent) => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    // Towards the middle of the screen opens.
    const dx = d.x - e.clientX;
    if (Math.abs(e.clientY - d.y) > Math.abs(dx)) return;
    if (dx > DRAG) onOpenChange?.(true);
    else if (dx < -DRAG) onOpenChange?.(false);
  };

  return (
    <>
      {open && <div className="edge-scrim" onClick={() => onOpenChange?.(false)} />}
      <div
        id={id}
        className={`edge-panel edge-panel--right${full ? " edge-panel--full" : ""}`}
        role="dialog"
        aria-label={label}
        data-open={open}
        inert={!open ? true : undefined}
        onPointerDown={full ? undefined : onDown}
        onPointerUp={full ? undefined : onUp}
        {...dismiss}
      >
        {children}
      </div>
      {available && !full && (
        <button
          ref={tab}
          type="button"
          className="edge-tab edge-tab--right"
          data-open={open}
          aria-label={open ? `Close ${label}` : `Open ${label}`}
          aria-expanded={open}
          aria-controls={id}
          onPointerDown={onDown}
          onPointerUp={(e) => {
            const d = drag.current;
            onUp(e);
            // A tap (no drag) toggles.
            if (d && Math.abs(e.clientX - d.x) <= DRAG && Math.abs(e.clientY - d.y) <= DRAG) onOpenChange?.(!open);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              onOpenChange?.(!open);
            }
          }}
        >
          <span className="edge-tab__grip" aria-hidden="true">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4">
              <path d={open ? "M9 5l7 7-7 7" : "M15 5l-7 7 7 7"} />
            </svg>
          </span>
        </button>
      )}
    </>
  );
}
