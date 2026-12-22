/**
 * Your own colours on a built-in skin (Settings → Appearance): an accent and a background,
 * for the standard look and for Bubble. Two picks make every colour token they touch, in
 * light and in dark, moved only as far as it takes to keep text and buttons readable.
 *
 * Kept in this browser, like the choice of skin. "Duplicate" saves the result as a skin on
 * the server.
 */
import { clamp, hexToHsl, hslToHex, normalHex, type Hsl } from "../ui/colourLogic";
import { contrastRatio, type ThemeMode, type UserTheme } from "./userTheme";

export interface SkinColours {
  accent?: string;
  background?: string;
}

/** Id of the standard look while it carries your colours (without them it has no id). */
export const STANDARD_ID = "builtin:fieldwork";
/** The skins that take your colours. */
export const COLOURABLE = [STANDARD_ID, "builtin:bubble"];

export const ACCENT_PRESETS = ["#DA4B27", "#E0457B", "#A65BD6", "#5C6BC8", "#2F7FD1", "#1F9A8A", "#4E9A3A", "#D19A1F"];
export const BACKGROUND_PRESETS = ["#F5F3EC", "#F1F3FC", "#FBEFF4", "#F4EEFB", "#EAF4FB", "#E9F6F1", "#FBF4E3", "#F1F1F1"];

const KEY = "fw-skin-colours";

function all(): Record<string, SkinColours> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, SkinColours>) : {};
  } catch {
    return {};
  }
}

const clean = (c: SkinColours | undefined): SkinColours => {
  const accent = typeof c?.accent === "string" ? normalHex(c.accent) : null;
  const background = typeof c?.background === "string" ? normalHex(c.background) : null;
  return { ...(accent ? { accent } : {}), ...(background ? { background } : {}) };
};

export const savedColours = (id: string): SkinColours => clean(all()[id]);

export function saveColours(id: string, colours: SkinColours): void {
  const next = { ...all(), [id]: clean(colours) };
  if (!Object.keys(next[id]).length) delete next[id];
  try {
    if (Object.keys(next).length) localStorage.setItem(KEY, JSON.stringify(next));
    else localStorage.removeItem(KEY);
  } catch {
    /* storage unavailable: the colours still apply for this session */
  }
}

// The schemes' panels closest to mid-grey: what reads on these reads on every scheme.
const SCHEME_GROUNDS: Record<ThemeMode, string[]> = { light: ["#E5E0CD"], dark: ["#303A28"] };
const GROUNDS = ["--fw-background", "--fw-surface", "--fw-raised"];

/** `c`, darker (light mode) or lighter (dark mode) until it has `min` contrast on all of `grounds`. */
function readable(c: Hsl, grounds: string[], min: number, mode: ThemeMode): string {
  const step = mode === "light" ? -1 : 1;
  for (let l = c.l; ; l = clamp(l + step, 0, 100)) {
    const hex = hslToHex({ ...c, l });
    const end = step < 0 ? l <= 0 : l >= 100;
    if (end || grounds.every((g) => (contrastRatio(hex, g) ?? 0) >= min)) return hex;
  }
}

function backgroundTokens(pick: string, mode: ThemeMode): Record<string, string> {
  const { h, s, l } = hexToHsl(pick);
  const light = mode === "light";
  // The pick itself where it suits the mode, else its hue at that mode's own lightness.
  const base = light ? (l >= 70 ? clamp(l, 90, 97) : 95) : l <= 30 ? clamp(l, 9, 18) : 15;
  const sat = light ? Math.min(s, 70) : Math.min(s * 0.6, 32);
  const at = (d: number) => hslToHex({ h, s: sat, l: clamp(base + d, 0, 100) });
  const grounds = { "--fw-background": at(0), "--fw-surface": at(light ? -4 : 4), "--fw-raised": at(light ? 3 : 8) };
  const on = Object.values(grounds);
  return {
    ...grounds,
    "--fw-border": at(light ? -11 : 18),
    "--fw-text": readable({ h, s: Math.min(s, light ? 25 : 30), l: light ? 22 : 93 }, on, 7, mode),
    "--fw-muted": readable({ h, s: Math.min(s, 18), l: light ? 40 : 74 }, on, 4.6, mode),
  };
}

function accentTokens(pick: string, grounds: string[], mode: ThemeMode, focus: boolean): Record<string, string> {
  const accent = readable(hexToHsl(pick), grounds, 3.1, mode);
  const a = hexToHsl(accent);
  // Buttons in light mode: a shade darker when that is all a white label needs.
  const darker = readable(a, ["#FFFFFF"], 4.5, "light");
  const fill = mode === "light" && a.l - hexToHsl(darker).l <= 14 ? darker : accent;
  const c = hexToHsl(fill);
  const soft = hslToHex({ h: c.h, s: Math.min(c.s, 40), l: 10 });
  const reads = (label: string) => (contrastRatio(label, fill) ?? 0) >= 4.5;
  const label = reads("#FFFFFF") ? "#FFFFFF" : reads(soft) ? soft : "#000000";
  return {
    "--fw-accent": accent,
    "--fw-accent-hover": fill,
    "--fw-on-accent": label,
    // Away from the label's colour: hovering only makes it easier to read.
    "--fw-button-hover": hslToHex({ ...c, l: clamp(c.l + (label === "#FFFFFF" ? -8 : 8), 0, 100) }),
    ...(focus ? { "--fw-focus": accent } : {}),
  };
}

/** `theme` (null = the standard look) in your colours; the same theme when there are none. */
export function coloured(theme: UserTheme | null, colours: SkinColours): UserTheme | null {
  const { accent, background } = clean(colours);
  if (!accent && !background) return theme;
  const forMode = (mode: ThemeMode) => {
    const own = { ...(theme?.tokens ?? {}), ...(theme?.[mode] ?? {}), ...(background ? backgroundTokens(background, mode) : {}) };
    const grounds = GROUNDS.every((g) => g in own) ? GROUNDS.map((g) => own[g]) : SCHEME_GROUNDS[mode];
    // A skin whose focus ring is its accent keeps it that way.
    const focus = !!theme && theme[mode]?.["--fw-focus"] !== undefined;
    return {
      ...(theme?.[mode] ?? {}),
      ...(background ? backgroundTokens(background, mode) : {}),
      ...(accent ? accentTokens(accent, grounds, mode, focus) : {}),
    };
  };
  return {
    ...(theme ?? { name: "Fieldwork", tokens: {} }),
    light: forMode("light"),
    dark: forMode("dark"),
  };
}
