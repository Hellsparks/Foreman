/** Colour arithmetic for ui/ColourField and theme/skinColours. Hues 0–360, the rest 0–100. */

export interface Hsv {
  h: number;
  s: number;
  v: number;
}

export interface Hsl {
  h: number;
  s: number;
  l: number;
}

export const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

/** "#RRGGBB" from "f80", "#ff8800", " FF8800 "…, or null. */
export function normalHex(text: string): string | null {
  const t = text.trim().replace(/^#/, "");
  const six = /^[0-9a-f]{3}$/i.test(t) ? [...t].map((c) => c + c).join("") : t;
  return /^[0-9a-f]{6}$/i.test(six) ? `#${six.toUpperCase()}` : null;
}

const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as [number, number, number];
const toHex = (channels: number[]) =>
  `#${channels.map((c) => Math.round(clamp(c, 0, 1) * 255).toString(16).padStart(2, "0")).join("").toUpperCase()}`;

function hueOf(r: number, g: number, b: number): number {
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  if (!d) return 0;
  const h = max === r ? (g - b) / d : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return (h * 60 + 360) % 360;
}

/** `hex` is "#RRGGBB" (see normalHex). */
export function hexToHsv(hex: string): Hsv {
  const [r, g, b] = rgb(hex);
  const max = Math.max(r, g, b);
  return { h: hueOf(r, g, b), s: max ? ((max - Math.min(r, g, b)) / max) * 100 : 0, v: max * 100 };
}

export function hsvToHex({ h, s, v }: Hsv): string {
  const f = (n: number) => {
    const k = (n + h / 60) % 6;
    return (v / 100) * (1 - (s / 100) * Math.max(0, Math.min(k, 4 - k, 1)));
  };
  return toHex([f(5), f(3), f(1)]);
}

export function hexToHsl(hex: string): Hsl {
  const [r, g, b] = rgb(hex);
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  return { h: hueOf(r, g, b), s: d ? (d / (1 - Math.abs(2 * l - 1))) * 100 : 0, l: l * 100 };
}

export function hslToHex({ h, s, l }: Hsl): string {
  const a = (s / 100) * Math.min(l / 100, 1 - l / 100);
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    return l / 100 - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
  };
  return toHex([f(0), f(8), f(4)]);
}
