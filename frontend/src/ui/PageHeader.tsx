/**
 * One page header for every page (plan 09 phase B).
 *
 * Desktop: title, an optional one-line stats line, one primary action and a
 * "⋯" menu for the rest. Children (section tabs) render under the title row.
 *
 * Phone (doc 06 §1): the 48 px top bar carries the title ("Jobs · History") and
 * at most two icon buttons: the page's own (`phoneActions`, e.g. a search) and
 * one "⋯" that holds the primary action and the rest. The page's own heading
 * stays for screen readers only; the stats line is hidden.
 */
import type { ReactNode } from "react";
import { useHref, useNavigate } from "react-router-dom";
import { usePhone } from "../hooks/useMediaQuery";
import OverflowMenu from "./OverflowMenu";
import { HeaderActions, PageSearchSlot, PhoneTitle } from "./PhoneHeader";
import { Menu } from "./Popover";

export interface PageAction {
  label: string;
  /** A button action. */
  onClick?: () => void;
  /** An in-app route instead of a button. */
  to?: string;
  disabled?: boolean;
  danger?: boolean;
}

interface Props {
  title: string;
  /** Phone header suffix: "Jobs · History". */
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

export default function PageHeader({ title, section, stats, primary, more = [], phoneActions, phoneStats, children, className }: Props) {
  const phone = usePhone();
  const nav = useNavigate();
  const primaryHref = useHref(primary?.to ?? ".");
  const run = (a: PageAction) => (a.to ? nav(a.to) : a.onClick?.());
  const menuItems = (primary ? [primary, ...more] : more).map((a) => ({
    label: a.label,
    disabled: a.disabled,
    danger: a.danger,
    onSelect: () => run(a),
  }));

  return (
    <header className={`ui-page-head${className ? ` ${className}` : ""}`}>
      <div className="ui-page-head__row">
        <div className="ui-page-head__text">
          <h1 className="ui-page-head__title phone-dup-title">{title}</h1>
          {stats != null && !phone && <p className="ui-page-head__stats">{stats}</p>}
        </div>
        {!phone && (primary || more.length > 0) && (
          <div className="ui-page-head__actions">
            {more.length > 0 && (
              <Menu
                label={`${title} actions`}
                items={more.map((a) => ({ label: a.label, disabled: a.disabled, danger: a.danger, onSelect: () => run(a) }))}
                trigger={(t) => (
                  <button {...t} type="button" className="ui-page-head__more" aria-label={`More ${title.toLowerCase()} actions`}>
                    <Dots />
                  </button>
                )}
              />
            )}
            {primary &&
              (primary.to && !primary.disabled ? (
                <a
                  className="ui-page-head__primary"
                  href={primaryHref}
                  onClick={(e) => {
                    e.preventDefault();
                    nav(primary.to as string);
                  }}
                >
                  {primary.label}
                </a>
              ) : (
                <button type="button" className="ui-page-head__primary" disabled={primary.disabled} onClick={() => run(primary)}>
                  {primary.label}
                </button>
              ))}
          </div>
        )}
      </div>
      {children}
      <PhoneTitle>
        {phoneStats && stats != null ? (
          <span className="topbar__pstack">
            <span className="topbar__pstack-title">{title}</span>
            <small className="topbar__pstats">{stats}</small>
          </span>
        ) : (
          <>
            {title}
            {section != null && section !== "" ? <span> · {section}</span> : null}
          </>
        )}
      </PhoneTitle>
      {phone && (
        <HeaderActions>
          <PageSearchSlot />
          {phoneActions}
          {menuItems.length > 0 && <OverflowMenu label={`${title} actions`} items={menuItems} />}
        </HeaderActions>
      )}
    </header>
  );
}
