import { useFilament } from "../filament/policy";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import type { ConnectionState } from "../hooks/useEventStream";
import { useRoute } from "../desktop/route";
import { usePhone } from "../hooks/useMediaQuery";
import AttentionBell from "../attention/AttentionBell";

/** True only when running inside the Tauri shell. */
export const IS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Pages portal their title/status into this element. */
export const TOPBAR_SLOT_ID = "topbar-page-slot";
/** Phone: pages portal their own header buttons (search, "⋯") into this element. */
export const TOPBAR_ACTIONS_ID = "topbar-actions-slot";

/** Anything under the pointer that has its own click behaviour; the bar must not drag from these. */
const NO_DRAG = "button, a, input, select, textarea, label, [role='tab'], [role='menu'], [role='menuitem'], [contenteditable='true'], [data-no-drag]";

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

export function WindowControls() {
  const win = getCurrentWindow();

  return (
    <div className="topbar__wc" role="group" aria-label="Window controls">
      {/* Minimize */}
      <button
        type="button"
        className="topbar__wc-btn"
        aria-label="Minimize"
        onClick={() => win.minimize()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <line x1="1" y1="5" x2="9" y2="5" />
        </svg>
      </button>

      {/* Maximize / restore */}
      <button
        type="button"
        className="topbar__wc-btn"
        aria-label="Maximize or restore"
        onClick={() => win.toggleMaximize()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <rect x="1" y="1" width="8" height="8" />
        </svg>
      </button>

      {/* Close */}
      <button
        type="button"
        className="topbar__wc-btn topbar__wc-btn--close"
        aria-label="Close"
        onClick={() => win.close()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <line x1="1" y1="1" x2="9" y2="9" />
          <line x1="9" y1="1" x2="1" y2="9" />
        </svg>
      </button>
    </div>
  );
}

const PAGE_TITLES: [string, string][] = [
  ["/fleet", "Fleet"], ["/printer", "Printer"], ["/jobs", "Jobs"], ["/library", "Library"],
  ["/projects", "Projects"], ["/filament", "Filament"], ["/service", "Service"],
  ["/tools", "Tools"], ["/settings", "Settings"], ["/attention", "Attention"], ["/start", "Start print"],
  ["/setup", "Setup"],
];

/** Phone header title: the section the route belongs to. */
function pageTitle(pathname: string): string {
  return PAGE_TITLES.find(([p]) => pathname === p || pathname.startsWith(p + "/"))?.[1] ?? "Foreman";
}

interface TopBarProps {
  connectionState: ConnectionState;
}

export default function TopBar({ connectionState: _connectionState }: TopBarProps) {
  const route = useRoute();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const phone = usePhone();
  // Phone only: the search field is a button until tapped (see Shell.css).
  const [searchOpen, setSearchOpen] = useState(false);
  const { spools } = useFilament();
  const searchScope = spools ? "printers, files, spools" : "printers, files";
  const searchRef = useRef<HTMLInputElement>(null);

  return (
    <header
      className="topbar"
      role="banner"
      data-search-open={searchOpen}
      onDragStart={(e) => e.preventDefault()}
      onMouseDown={onTitleBarMouseDown}
    >
      <div id={TOPBAR_SLOT_ID} className="topbar__page" />
      {/* Phone: page title (hidden when the page puts its own header in the slot). */}
      <p className="topbar__title" aria-hidden="true">{pageTitle(pathname)}</p>

      {route?.via && (
        <span className="topbar__via" title={`${route.serverName} via ${route.address}`}>
          via {route.via}
        </span>
      )}

      {/* Search field */}
      <label className="topbar__search" aria-label="Search or run a command">
        <svg
          width="18"
          height="18"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
          aria-hidden="true"
          style={{ flexShrink: 0 }}
        >
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-4-4" />
        </svg>
        <input
          type="search"
          className="topbar__search-input"
          placeholder={`Search ${searchScope}…${phone ? "" : " or type a command"}`}
          aria-keyshortcuts="Control+k"
          ref={searchRef}
          onBlur={() => setSearchOpen(false)}
        />
        <kbd className="topbar__kbd">Ctrl K</kbd>
      </label>

      {/* Phone: page header buttons; when present they replace the global search. */}
      <div id={TOPBAR_ACTIONS_ID} className="topbar__actions" />

      {/* Phone: search icon that expands the field to full width. */}
      <button
        type="button"
        className="topbar__search-toggle"
        aria-label="Search"
        aria-expanded={searchOpen}
        onClick={() => {
          setSearchOpen(true);
          // The field is display:none until the state applies.
          requestAnimationFrame(() => searchRef.current?.focus());
        }}
      >
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="M20 20l-4-4" />
        </svg>
      </button>

      {/* Spacer: pushes the buttons right. The whole bar drags (onTitleBarMouseDown). */}
      <div className="topbar__spacer" style={{ flex: 1 }} />

      {/* Send — primary: navigate to Library */}
      <button
        type="button"
        className="topbar__btn topbar__btn--primary"
        aria-label="Send a file to a printer"
        onClick={() => navigate("/library")}
      >
        <svg
          width="18"
          height="18"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          aria-hidden="true"
        >
          <path d="M12 16V4M7 9l5-5 5 5M4 20h16" />
        </svg>
        Send
      </button>

      {/* Attention: bell + count, opens the open items (§3, doc 06) */}
      <AttentionBell />

      {/* Window controls — Tauri only */}
      {IS_TAURI && <WindowControls />}
    </header>
  );
}
