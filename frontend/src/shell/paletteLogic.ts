/**
 * Command palette logic (docs/03 "Command palette"): the action registry,
 * recent items and how search hits and actions become the option list.
 * Kept free of React so it can be unit-tested.
 */
import type { SearchHit, SearchKind } from "../api/search";

/** Something the palette can do without a search hit. */
export interface PaletteAction {
  id: string;
  label: string;
  /** Extra words it answers to ("new", "create"…). */
  keywords?: string;
  /** Route to open… */
  href?: string;
  /** …or a shell command. */
  command?: "send";
  /** Needs filament tracking (Spoolman) on. */
  needsSpools?: boolean;
}

export const ACTIONS: PaletteAction[] = [
  { id: "send", label: "Send a file to a printer…", keywords: "print upload start", command: "send" },
  { id: "add-spool", label: "Add spool", keywords: "new create filament stock", href: "/filament?new=spool", needsSpools: true },
  { id: "new-project", label: "New project", keywords: "create", href: "/projects/new" },
  { id: "new-template", label: "New project template", keywords: "create", href: "/projects/templates/new" },
  { id: "add-printer", label: "Add printer", keywords: "new create setup discover", href: "/settings/printers" },
  { id: "go-fleet", label: "Go to Fleet", keywords: "printers home", href: "/fleet" },
  { id: "go-jobs", label: "Go to Jobs", keywords: "queue", href: "/jobs" },
  { id: "go-history", label: "Print history", keywords: "jobs past finished failed", href: "/jobs?tab=history" },
  { id: "go-library", label: "Go to Library", keywords: "files models gcode", href: "/library" },
  { id: "go-models", label: "Go to Models", keywords: "makerworld printables download browse search", href: "/models" },
  { id: "go-projects", label: "Go to Projects", href: "/projects" },
  { id: "go-filament", label: "Go to Filament", keywords: "spools", href: "/filament", needsSpools: true },
  { id: "go-filaments", label: "Filaments", keywords: "materials catalogue", href: "/filament?tab=filaments", needsSpools: true },
  { id: "go-inventory", label: "Filament inventory", keywords: "stock low", href: "/filament?tab=inventory", needsSpools: true },
  { id: "go-service", label: "Go to Service", keywords: "maintenance tasks", href: "/service" },
  { id: "go-tools", label: "Go to Tools", keywords: "calibration swatch", href: "/tools" },
  { id: "go-attention", label: "Attention", keywords: "notifications alerts bell", href: "/attention" },
  { id: "go-settings", label: "Go to Settings", keywords: "preferences", href: "/settings" },
];

/** Settings sections become "Settings: Printers" etc. */
export function settingsActions(sections: { id: string; label: string }[]): PaletteAction[] {
  return sections.map((s) => ({ id: `settings-${s.id}`, label: `Settings: ${s.label}`, keywords: "settings preferences", href: `/settings/${s.id}` }));
}

export function words(q: string): string[] {
  return q.toLowerCase().split(/\s+/).filter(Boolean);
}

/** Actions whose label or keywords hold every word, best first: label start, then any label word start. */
export function matchActions(actions: PaletteAction[], q: string): PaletteAction[] {
  const w = words(q);
  if (!w.length) return [];
  const score = (a: PaletteAction) => {
    const l = a.label.toLowerCase();
    if (l.startsWith(q.trim().toLowerCase())) return 0;
    if (l.split(/[\s:]+/).some((x) => x.startsWith(w[0]))) return 1;
    return 2;
  };
  return actions
    .filter((a) => {
      const hay = `${a.label} ${a.keywords ?? ""}`.toLowerCase();
      return w.every((x) => hay.includes(x));
    })
    .map((a, i) => ({ a, i, s: score(a) }))
    .sort((x, y) => x.s - y.s || x.i - y.i)
    .map((x) => x.a);
}

export const KIND_LABEL: Record<SearchKind, string> = {
  printer: "Printers",
  file: "Files",
  spool: "Spools",
  filament: "Filaments",
  project: "Projects",
  job: "Jobs",
  task: "Service tasks",
};

/** One row in the list. */
export type PaletteOption =
  | { key: string; type: "hit"; hit: SearchHit }
  | { key: string; type: "action"; action: PaletteAction }
  /** "Mark <task> done" for a service task hit. */
  | { key: string; type: "done"; hit: SearchHit };

export interface PaletteGroup {
  label: string;
  options: PaletteOption[];
}

export const hitKey = (h: SearchHit) => `${h.kind}:${h.id}`;

/**
 * Groups for a typed query: matching actions, then hits by kind (server
 * order). Actions go first when one starts with the query ("add sp…"),
 * else last. Each task hit gets a "Mark … done" row after it.
 */
export function buildGroups(q: string, hits: SearchHit[], actions: PaletteAction[], maxActions = 5): PaletteGroup[] {
  const acts = matchActions(actions, q).slice(0, maxActions);
  const actGroup: PaletteGroup | null = acts.length
    ? { label: "Actions", options: acts.map((a) => ({ key: `action:${a.id}`, type: "action" as const, action: a })) }
    : null;
  const byKind = new Map<SearchKind, PaletteOption[]>();
  for (const h of hits) {
    const list = byKind.get(h.kind) ?? [];
    list.push({ key: hitKey(h), type: "hit", hit: h });
    if (h.kind === "task") list.push({ key: `done:${h.id}`, type: "done", hit: h });
    byKind.set(h.kind, list);
  }
  const hitGroups = [...byKind.entries()].map(([k, options]) => ({ label: KIND_LABEL[k], options }));
  const actionsFirst = acts.length > 0 && acts[0].label.toLowerCase().startsWith(q.trim().toLowerCase());
  if (!actGroup) return hitGroups;
  return actionsFirst ? [actGroup, ...hitGroups] : [...hitGroups, actGroup];
}

// ── Recent items ────────────────────────────────────────────────────────────

export type Recent = { type: "hit"; hit: SearchHit } | { type: "action"; id: string };

export const RECENT_KEY = "foreman.palette.recent";
export const RECENT_MAX = 8;

export const recentKey = (r: Recent) => (r.type === "hit" ? hitKey(r.hit) : `action:${r.id}`);

/** `r` on top, duplicates removed, at most RECENT_MAX. */
export function pushRecent(list: Recent[], r: Recent): Recent[] {
  const k = recentKey(r);
  return [r, ...list.filter((x) => recentKey(x) !== k)].slice(0, RECENT_MAX);
}

export function loadRecent(storage: Pick<Storage, "getItem"> | null): Recent[] {
  try {
    const raw = storage?.getItem(RECENT_KEY);
    const v: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(v) ? (v.filter((x) => x && (x.type === "hit" ? x.hit?.href : x.type === "action" && x.id)) as Recent[]) : [];
  } catch {
    return [];
  }
}

/** Groups for an empty query: recent items, then a few actions. */
export function emptyGroups(recent: Recent[], actions: PaletteAction[], maxActions = 6): PaletteGroup[] {
  const byId = new Map(actions.map((a) => [a.id, a]));
  const rec: PaletteOption[] = [];
  for (const r of recent) {
    if (r.type === "hit") rec.push({ key: `recent:${hitKey(r.hit)}`, type: "hit", hit: r.hit });
    else {
      const a = byId.get(r.id);
      if (a) rec.push({ key: `recent:action:${a.id}`, type: "action", action: a });
    }
  }
  const groups: PaletteGroup[] = [];
  if (rec.length) groups.push({ label: "Recent", options: rec });
  groups.push({
    label: "Actions",
    options: actions.slice(0, maxActions).map((a) => ({ key: `action:${a.id}`, type: "action" as const, action: a })),
  });
  return groups;
}
