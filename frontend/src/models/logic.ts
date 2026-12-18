/** Pure helpers of the Models section (doc 24): licences, fleet fit, numbers, links. */
import type { MakerworldUsage, ModelCard, ModelCategory, ProfileVariant, Site } from "../api/modelsWeb";
import type { Tone } from "../ui";

export const SITE_LABEL: Record<Site, string> = { makerworld: "MakerWorld", printables: "Printables" };
export const SITE_HOME: Record<Site, string> = {
  makerworld: "https://makerworld.com",
  printables: "https://www.printables.com",
};

/** Licence codes as both sites spell them, upper-cased with the `CC-` prefix dropped. */
function norm(code: string): string {
  return code.trim().toUpperCase().replace(/^CC[-_ ]?(?=BY)/, "").replace(/\s+/g, " ");
}

/** Selling prints is allowed: CC0, BY, BY-SA, BY-ND. Unknown or personal-use licences are not. */
export function commercialOk(code: string | null | undefined): boolean {
  if (!code) return false;
  const c = norm(code);
  if (c === "CC0" || c === "PUBLIC DOMAIN") return true;
  if (!c.startsWith("BY")) return false;
  return !c.includes("NC");
}

/** Badge tone of a licence: green = commercial use OK, red = personal use only, amber = free but no selling. */
export function licenceTone(code: string | null | undefined): Tone {
  if (!code) return "off";
  if (commercialOk(code)) return "ok";
  const c = norm(code);
  if (c.startsWith("BY")) return "warn";
  return "bad";
}

/** Short badge text: `BY-NC-SA`, `CC0`, `SDFL` (MakerWorld's Standard Digital File License). */
export function licenceShort(code: string | null | undefined): string {
  if (!code) return "LICENCE ?";
  const c = norm(code);
  if (c.startsWith("STANDARD DIGITAL")) return "SDFL";
  return c.length > 14 ? c.slice(0, 14) + "…" : c;
}

/** MakerWorld licence codes that allow selling prints (the search filter). */
export function commercialCodes(all: string[]): string[] {
  return all.filter(commercialOk);
}

/** 12400 → "12.4k". */
export function compact(n: number | null | undefined): string {
  if (n == null) return "–";
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0).replace(/\.0$/, "")}k`;
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
}

/** 3900 s → "1 h 5 min"; 1320 → "22 min". */
export function duration(secs: number | null | undefined): string | null {
  if (secs == null || secs <= 0) return null;
  const m = Math.round(secs / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
}

export function grams(g: number | null | undefined): string | null {
  if (g == null || g <= 0) return null;
  return g < 10 ? `${g.toFixed(1).replace(/\.0$/, "")} g` : `${Math.round(g)} g`;
}

export function bytes(n: number | null | undefined): string | null {
  if (n == null) return null;
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** A pasted http(s) link (search treats it as "open this model"). */
export function looksLikeLink(s: string): boolean {
  return /^https?:\/\/\S+$/i.test(s.trim());
}

/** The site's description HTML as plain paragraphs (never inserted as HTML). */
export function htmlToParagraphs(html: string): string[] {
  if (!html.trim()) return [];
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc.querySelectorAll("script,style,iframe,object,embed").forEach((n) => n.remove());
  doc.querySelectorAll("br").forEach((n) => n.replaceWith("\n"));
  const blocks = doc.body.querySelectorAll("p,li,h1,h2,h3,h4,h5,h6,blockquote,pre");
  const parts = blocks.length
    ? [...blocks].filter((b) => !b.querySelector("p,li")).map((b) => b.textContent ?? "")
    : (doc.body.textContent ?? "").split(/\n{2,}/);
  return parts.map((t) => t.replace(/[ \t]+/g, " ").trim()).filter(Boolean);
}

/** Category tree flattened for a select: children indented under their parent. */
export function categoryOptions(cats: ModelCategory[]): [string, string][] {
  const out: [string, string][] = [];
  for (const c of cats) {
    out.push([c.id, c.name]);
    for (const k of c.children) out.push([k.id, ` ${k.name}`]);
  }
  return out;
}

/** Two sites' cards, one after the other (Both). */
export function interleave(a: ModelCard[], b: ModelCard[]): ModelCard[] {
  const out: ModelCard[] = [];
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    if (i < a.length) out.push(a[i]);
    if (i < b.length) out.push(b[i]);
  }
  return out;
}

// ── Fleet fit (MakerWorld print profiles) ─────────────────────────────────────

/** A Bambu printer of the fleet: its model name and nozzle (mm) when known. */
export interface FleetPrinter {
  name: string;
  model: string;
  nozzle: number | null;
}

/** Bambu model names from the serial prefix (as the server's driver does). */
const SERIAL_MODELS: Record<string, string> = {
  "00M": "X1 Carbon",
  "00W": "X1",
  "03W": "X1E",
  "01S": "P1P",
  "01P": "P1S",
  "030": "A1 Mini",
  "039": "A1",
};

export function modelFromSerial(serial: string | null | undefined): string | null {
  return serial ? (SERIAL_MODELS[serial.slice(0, 3)] ?? null) : null;
}

/** "Bambu Lab X1 Carbon", "X1C", "x1 carbon" → "x1c"; "A1 mini" → "a1mini". */
export function modelKey(name: string): string {
  const n = name.toLowerCase().replace(/bambu\s*lab/g, "").replace(/[^a-z0-9]/g, "");
  return n === "x1carbon" ? "x1c" : n;
}

export interface FitVerdict {
  tone: Tone;
  text: string;
  /** Prints on a fleet printer (its own printer, or one MakerWorld lists it for). */
  fits: boolean;
  /** Every fleet printer it fits, as `printerLabel` names them (its own printer first). */
  printers: string[];
}

const sameNozzle = (a: number | null, b: number | null) => a == null || b == null || Math.abs(a - b) < 0.01;

/** A fleet printer as fit lists name it: "X2D", or "bambu (A1)" when its name doesn't say the model. */
export function printerLabel(f: FleetPrinter): string {
  return modelKey(f.name).includes(modelKey(f.model)) ? f.name : `${f.name} (${f.model})`;
}

/** The printer models, each once with how many there are: "A1 · P1S ×2 · X2D". */
function byModels(fs: FleetPrinter[]): string {
  const n = new Map<string, number>();
  for (const f of fs) n.set(f.model, (n.get(f.model) ?? 0) + 1);
  return [...n].map(([m, c]) => (c > 1 ? `${m} ×${c}` : m)).join(" · ");
}

/** Whether a MakerWorld profile prints on the fleet: every printer it fits, not only the first. */
export function fitVerdict(p: ProfileVariant, fleet: FleetPrinter[]): FitVerdict | null {
  const made = p.printer;
  if (!made) return null;
  const targets = [made, ...p.also_fits];
  const byModel = fleet.filter((f) => targets.some((t) => modelKey(t.name || t.code) === modelKey(f.model)));
  const ok = byModel.filter((f) => sameNozzle(made.nozzle, f.nozzle));
  if (ok.length) {
    // Its own printer model first, then the others MakerWorld lists it for.
    const own = (f: FleetPrinter) => (modelKey(made.name || made.code) === modelKey(f.model) ? 0 : 1);
    const sorted = [...ok].sort((a, b) => own(a) - own(b));
    const names = [...new Set(sorted.map(printerLabel))];
    return { tone: "ok", text: `✔ Fits ${byModels(sorted)}`, fits: true, printers: names };
  }
  if (byModel.length && made.nozzle != null) {
    return { tone: "bad", text: `✖ No ${made.nozzle} mm nozzle on a ${made.name || made.code}`, fits: false, printers: [] };
  }
  return { tone: "warn", text: `⚠ Made for ${made.name || made.code}. Slice for your printer.`, fits: false, printers: [] };
}

/**
 * The whole model: every fleet printer at least one of its profiles fits, with how many
 * profiles fit each ("X2D" 3, "bambu (A1)" 1), most first.
 */
export function modelFits(profiles: ProfileVariant[], fleet: FleetPrinter[]): { printer: string; profiles: number }[] {
  const n = new Map<string, number>();
  for (const p of profiles) for (const name of fitVerdict(p, fleet)?.printers ?? []) n.set(name, (n.get(name) ?? 0) + 1);
  return [...n].map(([printer, profiles]) => ({ printer, profiles })).sort((a, b) => b.profiles - a.profiles);
}

// ── MakerWorld account in use ──────────────────────────────────────────────────

/** The account a MakerWorld import would use, as the header and footer show it. */
export function usageFor(usage: MakerworldUsage[]): MakerworldUsage | null {
  return usage.find((u) => u.own) ?? usage.find((u) => u.is_default) ?? null;
}

export function usageText(u: MakerworldUsage): string {
  const who = u.own ? "your account" : u.owner ? `default: ${u.label} (${u.owner}'s)` : `default: ${u.label}`;
  const n = u.limit != null ? `${u.today} of ${u.limit} downloads today` : `${u.today} download${u.today === 1 ? "" : "s"} today`;
  return `${n} · ${who}`;
}

export function atLimit(u: MakerworldUsage | null, now = Date.now()): boolean {
  if (!u) return false;
  if (u.blocked_until && Date.parse(u.blocked_until) > now) return true;
  return u.limit != null && u.today >= u.limit;
}

// ── Recently imported (this browser) ───────────────────────────────────────────

const RECENT_KEY = "foreman.models.recent";

export function recentImports(): ModelCard[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]") as unknown;
    return Array.isArray(v) ? (v as ModelCard[]) : [];
  } catch {
    return [];
  }
}

export function rememberImport(card: ModelCard): ModelCard[] {
  const next = [{ ...card, in_library: true }, ...recentImports().filter((c) => !(c.site === card.site && c.id === card.id))].slice(0, 12);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    /* storage full or off: the row just stays empty */
  }
  return next;
}
