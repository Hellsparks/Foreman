/**
 * Phone header pieces (doc 06 §1, §4). On desktop each renders nothing (or its
 * children unchanged), so desktop layout is untouched.
 *  - PhoneTitle: the header title (e.g. "Jobs · History") instead of the section name.
 *  - HeaderActions: page buttons in the header; they replace the global search.
 *  - HeaderSearch: a search icon that expands to a field over the whole header.
 */
import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { usePhone } from "../hooks/useMediaQuery";

const PAGE_SLOT = "topbar-page-slot";
const ACTIONS_SLOT = "topbar-actions-slot";

function useSlot(id: string): Element | null {
  const [el, setEl] = useState<Element | null>(null);
  useEffect(() => setEl(document.getElementById(id)), [id]);
  return el;
}

export function PhoneTitle({ children }: { children: ReactNode }) {
  const phone = usePhone();
  const slot = useSlot(PAGE_SLOT);
  if (!phone || !slot) return null;
  return createPortal(<p className="topbar__ptitle">{children}</p>, slot);
}

export function HeaderActions({ children }: { children: ReactNode }) {
  const phone = usePhone();
  const slot = useSlot(ACTIONS_SLOT);
  if (!phone || !slot) return null;
  return createPortal(children, slot);
}

interface SearchProps {
  value: string;
  onChange: (v: string) => void;
  /** Accessible name and placeholder ("Search this folder…"). */
  label: string;
}

/** Search icon → field over the whole header (Escape or ✕ closes; the query stays). */
export function HeaderSearch({ value, onChange, label }: SearchProps) {
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (open) input.current?.focus();
  }, [open]);
  if (!open) {
    return (
      <button type="button" className="topbar__search-toggle topbar__psearch-btn" aria-label={label} onClick={() => setOpen(true)} data-active={value ? "true" : undefined}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-4-4" />
        </svg>
      </button>
    );
  }
  return (
    <div className="topbar__psearch">
      <input
        ref={input}
        type="search"
        className="topbar__psearch-input"
        aria-label={label}
        placeholder={label}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && setOpen(false)}
      />
      <button type="button" className="topbar__psearch-close" aria-label="Close search" onClick={() => setOpen(false)}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
          <path d="M5 5l14 14M19 5L5 19" />
        </svg>
      </button>
    </div>
  );
}

// ── Page slots ───────────────────────────────────────────────────────────────
// A PageHeader and its page's FilterBar lend each other a spot, whatever order
// the two mount in: the search icon sits before the "⋯" in the header, and the
// page's primary action ("Add spool") at the right end of the filter row.

function makeSlot(className: string) {
  let slot: HTMLElement | null = null;
  const listeners = new Set<() => void>();
  const set = (el: HTMLElement | null) => {
    if (slot === el) return;
    slot = el;
    listeners.forEach((l) => l());
  };
  const subscribe = (l: () => void) => {
    listeners.add(l);
    return () => listeners.delete(l);
  };
  return {
    Slot: () => <span className={className} ref={set} />,
    useSlot: () => useSyncExternalStore(subscribe, () => slot),
  };
}

const search = makeSlot("topbar__search-slot");
/** Rendered by PageHeader inside its header actions. */
export const PageSearchSlot = search.Slot;
/** The current page's search slot, or null when the page has no PageHeader. */
export const usePageSearchSlot = search.useSlot;

const primary = makeSlot("ui-fbar__primary");
/** Rendered by FilterBar at the end of its row. */
export const PagePrimarySlot = primary.Slot;
/** The filter row's spot for the primary action, or null when there is no row. */
export const usePagePrimarySlot = primary.useSlot;
