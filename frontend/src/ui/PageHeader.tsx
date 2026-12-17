/**
 * One page header for every page (plan 09 phase B).
 *
 * Desktop: title, an optional one-line stats line and a "⋯" menu for the rest.
 * Children (section tabs) render under the title row.
 *
 * Phone (doc 06 §1): the 48 px top bar carries the sub-page name ("Spools"),
 * or the section name where there is none, and at most two icon buttons: the
 * page's own (`phoneActions`, e.g. a search) and a "⋯" when it has two or more
 * actions. The page's own heading stays for screen readers only; the stats line
 * is hidden.
 *
 * The primary action ("Add spool") sits at the right end of the page's filter
 * row, which stays put while the list scrolls. Without a filter row it is in
 * the header on desktop and in its own row on phone.
 */
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import { useHref, useNavigate } from "react-router-dom";
import { usePhone } from "../hooks/useMediaQuery";
import OverflowMenu from "./OverflowMenu";
import { HeaderActions, PageSearchSlot, PhoneTitle, usePagePrimarySlot } from "./PhoneHeader";
import { Menu } from "./Popover";

export interface PageAction {
  label: string;
  /** A button action. */
  onClick?: () => void;
  /** An in-app route instead of a button. */
  to?: string;
  disabled?: boolean;
  danger?: boolean;
  /** Doc 22 W2: the person lacks the permission. Shown greyed with this tooltip ("Needs: …"), does nothing. */
  locked?: string;
}

interface Props {
  title: string;
  /** The sub-page: on phone it is the header title instead of `title`. */
  section?: ReactNode;
  /** One line of figures under the title (desktop only). */
  stats?: ReactNode;
  /** The page's one primary action. */
  primary?: PageAction | null;
  /** Everything else: the "⋯" menu. */
  more?: PageAction[];
  /** Phone: icon buttons for the header, before the "⋯" (e.g. HeaderSearch). */
  phoneActions?: ReactNode;
  /** Phone: show the stats line under the title inside the 48 px header (Fleet). */
  phoneStats?: boolean;
  /** Under the title row (section tabs). */
  children?: ReactNode;
  className?: string;
}

const Dots = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
    <circle cx="5" cy="12" r="2" />
    <circle cx="12" cy="12" r="2" />
    <circle cx="19" cy="12" r="2" />
  </svg>
);

function ActionButton({ action, className, run }: { action: PageAction; className: string; run: (a: PageAction) => void }) {
  const href = useHref(action.to ?? ".");
  if (action.locked) {
    return (
      <button type="button" className={className} aria-disabled="true" data-locked="" title={action.locked}>
        {action.label}
      </button>
    );
  }
  if (action.to && !action.disabled) {
    return (
      <a
        className={className}
        href={href}
        onClick={(e) => {
          e.preventDefault();
          run(action);
        }}
      >
        {action.label}
      </a>
    );
  }
  return (
    <button type="button" className={className} disabled={action.disabled} onClick={() => run(action)}>
      {action.label}
    </button>
  );
}

export default function PageHeader({ title, section, stats, primary, more = [], phoneActions, phoneStats, children, className }: Props) {
  const phone = usePhone();
  const nav = useNavigate();
  const slot = usePagePrimarySlot();
  const run = (a: PageAction) => (a.to ? nav(a.to) : a.onClick?.());
  const menuItems = more.map((a) => ({
    label: a.label,
    disabled: a.disabled || !!a.locked,
    danger: a.danger,
    onSelect: () => run(a),
  }));
  // Phone: a "⋯" with a single entry is just that entry, as a button.
  const lone = phone && more.length === 1 ? more[0] : null;
  const buttons = (lone || primary) && (
    <>
      {lone && <ActionButton action={lone} className="ui-page-head__secondary" run={run} />}
      {primary && <ActionButton action={primary} className="ui-page-head__primary" run={run} />}
    </>
  );
  const inRow = buttons && slot ? createPortal(buttons, slot) : null;

  return (
    <header className={`ui-page-head${className ? ` ${className}` : ""}`}>
      <div className="ui-page-head__row">
        <div className="ui-page-head__text">
          <h1 className="ui-page-head__title phone-dup-title">{title}</h1>
          {stats != null && !phone && <p className="ui-page-head__stats">{stats}</p>}
        </div>
        {!phone && (more.length > 0 || (primary && !slot)) && (
          <div className="ui-page-head__actions">
            {more.length > 0 && (
              <Menu
                label={`${title} actions`}
                items={menuItems}
                trigger={(t) => (
                  <button {...t} type="button" className="ui-page-head__more" aria-label={`More ${title.toLowerCase()} actions`}>
                    <Dots />
                  </button>
                )}
              />
            )}
            {!slot && buttons}
          </div>
        )}
      </div>
      {inRow}
      {phone && !slot && buttons && <div className="ui-actionrow">{buttons}</div>}
      {children}
      <PhoneTitle>
        {phoneStats && stats != null ? (
          <span className="topbar__pstack">
            <span className="topbar__pstack-title">{title}</span>
            <small className="topbar__pstats">{stats}</small>
          </span>
        ) : (
          section || title
        )}
      </PhoneTitle>
      {phone && (
        <HeaderActions>
          <PageSearchSlot />
          {phoneActions}
          {menuItems.length > 1 && <OverflowMenu label={`${title} actions`} items={menuItems} />}
        </HeaderActions>
      )}
    </header>
  );
}
