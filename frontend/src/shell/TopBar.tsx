import { useFilament } from "../filament/policy";
import { IS_TAURI, WindowControls, onTitleBarMouseDown } from "./window";
import { useRef, useState } from "react";
import { useLocation } from "react-router-dom";
import { useSend } from "../send/SendProvider";
import type { ConnectionState } from "../hooks/useEventStream";
import { useRoute } from "../desktop/route";
import { usePhone } from "../hooks/useMediaQuery";
import AttentionBell from "../attention/AttentionBell";

/** Pages portal their title/status into this element. */
export const TOPBAR_SLOT_ID = "topbar-page-slot";
/** Phone: pages portal their own header buttons (search, "⋯") into this element. */
export const TOPBAR_ACTIONS_ID = "topbar-actions-slot";

const PAGE_TITLES: [string, string][] = [
  ["/fleet", "Fleet"], ["/printer", "Printer"], ["/jobs", "Jobs"], ["/library", "Library"],
  ["/projects", "Projects"], ["/filament", "Filament"], ["/service", "Service"],
  ["/tools", "Tools"], ["/settings", "Settings"], ["/attention", "Attention"],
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
  const { openSend } = useSend();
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

      {/* Send — primary: the one Send dialog (phase D) */}
      <button
        type="button"
        className="topbar__btn topbar__btn--primary"
        aria-label="Send a file to a printer"
        aria-haspopup="dialog"
        onClick={() => openSend()}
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
