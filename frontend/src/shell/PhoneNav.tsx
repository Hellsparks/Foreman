import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Link, NavLink, useLocation } from "react-router-dom";
import { api, type PrinterWithStatus } from "../api/client";
import { OverlayPortal } from "../ui/Popover";
import { useFilament } from "../filament/policy";
import { SETTINGS_SECTIONS } from "../pages/Settings";
import { pageNeeds, SETTINGS_NEEDS, usePerms } from "../auth/permissions";
import { useLock } from "../auth/Locked";
import { useSend } from "../send/SendProvider";
import { FILAMENT_TABS, JOBS_TABS, TOOLS_RECORD_TABS, TOOLS_TABS } from "./sections";
import { useSheetGesture } from "./useSheetGesture";

// Icons from PhoneFleet.dc.html (viewBox 24, stroke 1.8).
const ICONS: Record<string, string> = {
  Fleet: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
  Jobs: "M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01",
  Start: "M7 4l13 8-13 8z",
  Filament: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 9a3 3 0 100 6 3 3 0 000-6z",
  Library: "M3 6h6l2 2h10v11H3z",
  Models: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9",
  Projects: "M12 3l9 5-9 5-9-5 9-5zM3 13l9 5 9-5",
  Service: "M14 7a4 4 0 00-5 5l-6 6 3 3 6-6a4 4 0 005-5l-3 3-3-3z",
  Tools: "M4 20l6-6M14 4l6 6-8 8-6-6zM9 9l6 6",
  Settings: "M12 9a3 3 0 100 6 3 3 0 000-6zM4 12h2M18 12h2M12 4v2M12 18v2M6.3 6.3l1.4 1.4M16.3 16.3l1.4 1.4M6.3 17.7l1.4-1.4M16.3 7.7l1.4-1.4",
};

function Icon({ name, size = 22, sw = 1.8 }: { name: string; size?: number; sw?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={sw} aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}

// Models is under Start print (swipe up on it), not here.
const MORE_ITEMS = [
  { to: "/library", label: "Library" },
  { to: "/projects", label: "Projects" },
  { to: "/service", label: "Service" },
  { to: "/tools", label: "Tools" },
  { to: "/settings", label: "Settings" },
];

/** The bottom-bar buttons that have a sheet. */
export type SheetKey = "fleet" | "jobs" | "start" | "filament" | "library" | "more";

const TITLES: Record<SheetKey, string> = { fleet: "Fleet", jobs: "Jobs", start: "Start print", filament: "Filament", library: "Library", more: "More" };

const under = (pathname: string, to: string) => pathname === to || pathname.startsWith(to + "/");

interface Props {
  sheet: { key: SheetKey; open: boolean };
  onSheet: (sheet: { key: SheetKey; open: boolean }) => void;
  /** Where the current page's section switcher renders (EdgePanel). */
  slotRef: (el: HTMLDivElement | null) => void;
}

/**
 * Bottom tab bar for phone (below 760 px), after PhoneFleet.dc.html and doc 06 §5:
 * Fleet · Jobs · Start print (accent, centre: opens the Send dialog) · Filament · More.
 * A tap goes there ("More" opens its sheet). Swipe up on a button, or long-press
 * it, for that section's pages as a list in a bottom sheet. Hidden on desktop.
 */
export default function PhoneNav({ sheet, onSheet, slotRef }: Props) {
  const { pathname, key: locationKey } = useLocation();
  const { openSend } = useSend();
  const { spools, filamentRecords } = useFilament();
  const perms = usePerms();
  const startLock = useLock()("print.start");
  const sheetId = useId();
  const sheetEl = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  const { key, open } = sheet;

  const close = useCallback(() => onSheet({ key, open: false }), [key, onSheet]);
  const openSheet = useCallback(
    (next: SheetKey) => {
      opener.current = document.activeElement as HTMLElement | null;
      onSheet({ key: next, open: true });
    },
    [onSheet],
  );
  const gesture = useSheetGesture<SheetKey>(openSheet);

  // A swipe up on the bar must stay ours: left to the browser it becomes a
  // fling, and the next tap only "stops" it, so the sheet's entries needed two
  // taps. React's touch listeners are passive, hence the listener by hand.
  const bar = useRef<HTMLElement>(null);
  useEffect(() => {
    const el = bar.current;
    const keep = (e: TouchEvent) => e.cancelable && e.preventDefault();
    el?.addEventListener("touchmove", keep, { passive: false });
    return () => el?.removeEventListener("touchmove", keep);
  }, []);

  // Any navigation closes the sheet.
  const closeLatest = useRef(close);
  closeLatest.current = close;
  useEffect(() => closeLatest.current(), [locationKey]);

  useEffect(() => {
    if (!open) return;
    closeRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        close();
        opener.current?.focus();
      }
    };
    // Swipe down closes, unless the list is scrolled and the finger is scrolling it back.
    const el = sheetEl.current;
    const body = el?.querySelector<HTMLElement>(".phone-sheet__list");
    let from: number | null = null;
    const onStart = (e: TouchEvent) => {
      from = !body || body.scrollTop <= 0 || !body.contains(e.target as Node) ? e.touches[0].clientY : null;
    };
    const onEnd = (e: TouchEvent) => {
      if (from != null && e.changedTouches[0].clientY - from > 48) close();
      from = null;
    };
    window.addEventListener("keydown", onKey);
    el?.addEventListener("touchstart", onStart, { passive: true });
    el?.addEventListener("touchend", onEnd);
    return () => {
      window.removeEventListener("keydown", onKey);
      el?.removeEventListener("touchstart", onStart);
      el?.removeEventListener("touchend", onEnd);
    };
  }, [open, close]);

  const onPrinter = under(pathname, "/printer");
  useEffect(() => {
    if (!open || key !== "fleet") return;
    api.listPrinters().then(setPrinters, () => setPrinters([]));
  }, [open, key]);

  // The fourth tab is Filament while spools are tracked, else Library (doc 07 §A).
  const fourth = spools && perms.canAny(pageNeeds("/filament"))
    ? { to: "/filament", label: "Filament", key: "filament" as const }
    : { ...MORE_ITEMS[0], key: "library" as const };
  // Pages the person can't open are left out (doc 22 W2).
  const more = MORE_ITEMS.filter((i) => i.to !== fourth.to && perms.canAny(pageNeeds(i.to)));
  const sections = SETTINGS_SECTIONS.filter((s) => perms.canAny(SETTINGS_NEEDS[s.id] ?? []));
  const inMore = more.some((i) => under(pathname, i.to));

  const slot = <div key="slot" ref={slotRef} className="phone-sheet__slot" />;

  const row = (to: string, label: string, icon?: string, current?: boolean) => (
    <li key={to}>
      <Link to={to} className="phone-sheet__link" aria-current={current ? "page" : undefined}>
        {icon && <Icon name={icon} />}
        <span>{label}</span>
      </Link>
    </li>
  );
  const sub = (to: string, label: string) => (
    <li key={to}>
      <NavLink to={to} className="phone-sheet__link phone-sheet__link--sub">
        <span>{label}</span>
      </NavLink>
    </li>
  );
  // ?tab= links: several share one path, so none of them is marked current.
  const tabLinks = (path: string, tabs: ReadonlyArray<readonly [string, string]>, subRows = false) =>
    tabs.map(([id, label]) => (
      <li key={id}>
        <Link to={`${path}?tab=${id}`} className={`phone-sheet__link${subRows ? " phone-sheet__link--sub" : ""}`}>
          <span>{label}</span>
        </Link>
      </li>
    ));

  let rows: ReactNode;
  if (key === "fleet") {
    rows = [
      onPrinter && <li key="slot">{slot}</li>,
      row("/fleet", "All printers", "Fleet", under(pathname, "/fleet")),
      !onPrinter && printers.map((p) => row(`/printer/${p.id}`, p.name)),
    ];
  } else if (key === "jobs") {
    rows = under(pathname, "/jobs") ? <li>{slot}</li> : tabLinks("/jobs", JOBS_TABS);
  } else if (key === "filament") {
    rows = under(pathname, "/filament") ? <li>{slot}</li> : tabLinks("/filament", FILAMENT_TABS);
  } else if (key === "start") {
    // What to print: a file (the Send dialog), or a model to slice first.
    rows = [
      <li key="send">
        <button
          type="button"
          className="phone-sheet__link"
          onClick={() => {
            close();
            openSend();
          }}
          {...startLock}
        >
          <Icon name="Start" />
          <span>Send a file…</span>
        </button>
      </li>,
      perms.canAny(pageNeeds("/models")) && row("/models", "Models", "Models", under(pathname, "/models")),
      under(pathname, "/models") && <li key="slot">{slot}</li>,
    ];
  } else if (key === "library") {
    rows = under(pathname, "/library") ? <li>{slot}</li> : row("/library", "Library", "Library");
  } else {
    rows = more.map(({ to, label }) => {
      const here = under(pathname, to);
      return (
        <li key={to}>
          <ul role="list" className="phone-sheet__group">
            {row(to, label, label, here)}
            {to === "/settings"
              ? sections.map((s) => sub(`/settings/${s.id}`, s.label))
              : here && <li key="slot">{slot}</li>}
            {to === "/tools" &&
              !here &&
              tabLinks("/tools", TOOLS_TABS.filter(([id]) => filamentRecords || !TOOLS_RECORD_TABS.includes(id)), true)}
          </ul>
        </li>
      );
    });
  }

  return (
    <>
      <nav ref={bar} className="phone-nav" aria-label="Main">
        <NavLink to="/fleet" className="phone-nav__btn" aria-current={onPrinter ? "page" : undefined} {...gesture("fleet")}>
          <Icon name="Fleet" />Fleet
        </NavLink>
        <NavLink to="/jobs" className="phone-nav__btn" {...gesture("jobs")}>
          <Icon name="Jobs" />Jobs
        </NavLink>
        <button
          type="button"
          className="phone-nav__btn phone-nav__btn--start"
          aria-haspopup="dialog"
          aria-current={under(pathname, "/models") ? "page" : undefined}
          {...gesture("start")}
          onClick={() => openSend()}
          {...startLock}
        >
          <Icon name="Start" size={24} sw={2} />Start print
        </button>
        <NavLink to={fourth.to} className="phone-nav__btn" {...gesture(fourth.key)}>
          <Icon name={fourth.label} />{fourth.label}
        </NavLink>
        <button
          type="button"
          className="phone-nav__btn"
          aria-haspopup="dialog"
          aria-expanded={open && key === "more"}
          aria-controls={sheetId}
          aria-current={inMore ? "page" : undefined}
          {...gesture("more")}
          onClick={(e) => {
            e.currentTarget.focus();
            if (open && key === "more") close();
            else openSheet("more");
          }}
        >
          <svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <circle cx="5" cy="12" r="2" /><circle cx="12" cy="12" r="2" /><circle cx="19" cy="12" r="2" />
          </svg>
          More
        </button>
      </nav>

      <OverlayPortal>
        {open && <div className="phone-sheet__scrim" onClick={close} />}
        <div
          ref={sheetEl}
          id={sheetId}
          className="phone-sheet phone-sheet--nav"
          role="dialog"
          aria-label={TITLES[key]}
          data-open={open}
          inert={!open ? true : undefined}
        >
          <div className="phone-sheet__head">
            <span className="phone-sheet__title">{TITLES[key]}</span>
            <button ref={closeRef} type="button" className="phone-sheet__close" aria-label="Close" onClick={close}>
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <path d="M5 5l14 14M19 5L5 19" />
              </svg>
            </button>
          </div>
          <ul className="phone-sheet__list" role="list">
            {rows}
          </ul>
        </div>
      </OverlayPortal>
    </>
  );
}
