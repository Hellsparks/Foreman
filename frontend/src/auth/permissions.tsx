/**
 * What the signed-in person may do (doc 22), from `GET /api/auth/me`. Pages they
 * can't open leave the nav; actions they can't do stay visible but locked, with a
 * "Needs: …" tooltip. The server checks every request anyway.
 */
import { createContext, useContext, type ReactNode } from "react";
import type { Catalogue, Me } from "../api/users";

export interface Perms {
  me: Me | null;
  can: (perm: string) => boolean;
  canAny: (perms: readonly string[]) => boolean;
  /** "Start prints" for `print.start` (the id when the catalogue isn't loaded). */
  label: (perm: string) => string;
}

const PermsContext = createContext<Perms | null>(null);

export function makePerms(me: Me | null, catalogue: Catalogue | null): Perms {
  const set = new Set(me?.permissions ?? []);
  const labels = new Map((catalogue?.permissions ?? []).map((p) => [p.id, p.label]));
  return {
    me,
    can: (p) => set.has(p),
    canAny: (ps) => ps.length === 0 || ps.some((p) => set.has(p)),
    label: (p) => labels.get(p) ?? p,
  };
}

/** Outside a signed-in tree (tests, dev pages) everything is allowed: the server decides. */
const ALLOW_ALL: Perms = {
  me: null,
  can: () => true,
  canAny: () => true,
  label: (p) => p,
};

export function PermsProvider({ value, children }: { value: Perms; children: ReactNode }) {
  return <PermsContext.Provider value={value}>{children}</PermsContext.Provider>;
}

export function usePerms(): Perms {
  return useContext(PermsContext) ?? ALLOW_ALL;
}

/** Tooltip text for a locked action. */
export function needsText(label: string): string {
  return `Needs: ${label}. Ask an admin.`;
}

/** Pages and the permissions that open them (any one is enough). */
export const PAGE_NEEDS: Record<string, readonly string[]> = {
  "/fleet": ["fleet.view"],
  "/printer": ["fleet.view"],
  "/jobs": ["queue.view"],
  "/library": ["library.view"],
  "/models": ["library.view"],
  "/projects": ["library.view"],
  "/filament": ["filament.view"],
  "/service": ["fleet.view"],
  "/tools": ["calibration.run", "filament.catalogue"],
  "/attention": ["fleet.view"],
  "/setup": ["settings.system"],
  // Settings always opens: everyone has their own password, appearance and keys.
  "/settings": [],
};

/** The permissions a path needs (by its first segment); none for unknown paths. */
export function pageNeeds(path: string): readonly string[] {
  const first = `/${path.split("/")[1] ?? ""}`;
  return PAGE_NEEDS[first] ?? [];
}

/** Settings sections and what they need (none = everyone). */
export const SETTINGS_NEEDS: Record<string, readonly string[]> = {
  printers: ["printer.manage"],
  // OrcaSlicer: find Orca, import presets, set printers up for slicing.
  slicing: ["slicer.presets", "printer.manage"],
  slicers: ["printer.manage"],
  filament: ["settings.system"],
  integrations: ["printer.manage"],
  people: ["users.manage"],
  remote: ["settings.system"],
  notifications: ["self.notifications"],
  backup: ["settings.system"],
  setup: ["settings.system"],
};
