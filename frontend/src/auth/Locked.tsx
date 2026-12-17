/**
 * Locked actions (doc 22 W2): the button stays where it is, greyed with a lock and a
 * "Needs: …" tooltip, instead of vanishing, so people see why they can't use it.
 */
import type { ButtonHTMLAttributes, MouseEvent } from "react";
import Button, { type ButtonVariant } from "../ui/Button";
import type { PageAction } from "../ui/PageHeader";
import { needsText, usePerms } from "./permissions";

export interface LockProps {
  "aria-disabled"?: true;
  "data-locked"?: "";
  title?: string;
  /** Replaces the button's own handler: spread these after `onClick`. */
  onClick?: (e: MouseEvent) => void;
}

function stop(e: MouseEvent) {
  e.preventDefault();
  e.stopPropagation();
}

/** Props that lock any button when `perm` is missing (spread them last). */
export function useLock(): (perm: string) => LockProps {
  const perms = usePerms();
  return (perm) =>
    perms.can(perm)
      ? {}
      : { "aria-disabled": true, "data-locked": "", title: needsText(perms.label(perm)), onClick: stop };
}

/** Lock a page header action (`PageAction`) when `perm` is missing. */
export function usePageLock(): (action: PageAction | null, perm: string) => PageAction | null {
  const perms = usePerms();
  return (action, perm) =>
    action && !perms.can(perm) ? { ...action, onClick: undefined, to: undefined, locked: needsText(perms.label(perm)) } : action;
}

export function LockIcon() {
  return (
    <svg className="locked__icon" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
      <rect x="5" y="11" width="14" height="10" />
      <path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </svg>
  );
}

interface LockedButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  perm: string;
  variant?: ButtonVariant;
}

/** A `Button` that needs `perm`: locked with a tooltip when the person lacks it. */
export function LockedButton({ perm, children, ...rest }: LockedButtonProps) {
  const lock = useLock()(perm);
  return (
    <Button {...rest} {...lock}>
      {lock["data-locked"] != null && <LockIcon />}
      {children}
    </Button>
  );
}
