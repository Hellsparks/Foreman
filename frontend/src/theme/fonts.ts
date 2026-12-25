/**
 * Fonts that ship inside Foreman (all SIL OFL 1.1, bundled from @fontsource, Latin subset).
 * Importing this module registers their @font-faces; a theme may name these families,
 * or system fallbacks, without any font file of its own.
 *
 * Licences are listed in Settings → About (BUNDLED_FONTS is the single source).
 */
import "@fontsource/jetbrains-mono/latin-400.css";
import "@fontsource/jetbrains-mono/latin-600.css";
import "@fontsource/chakra-petch/latin-500.css";
import "@fontsource/chakra-petch/latin-700.css";
import "@fontsource/nunito/latin-400.css";
import "@fontsource/nunito/latin-600.css";
import "@fontsource/nunito/latin-700.css";

export interface BundledFont {
  family: string;
  weights: string;
  licence: "OFL-1.1";
  /** Copyright holder as written in the font's own licence file. */
  holder: string;
  source: string;
}

export const BUNDLED_FONTS: BundledFont[] = [
  {
    family: "JetBrains Mono",
    weights: "400, 600",
    licence: "OFL-1.1",
    holder: "The JetBrains Mono Project Authors",
    source: "https://github.com/JetBrains/JetBrainsMono",
  },
  {
    family: "Chakra Petch",
    weights: "500, 700",
    licence: "OFL-1.1",
    holder: "The Chakra Petch Project Authors",
    source: "https://github.com/m4rc1e/Chakra-Petch",
  },
  {
    family: "Nunito",
    weights: "400, 600, 700",
    licence: "OFL-1.1",
    holder: "The Nunito Project Authors",
    source: "https://github.com/googlefonts/nunito",
  },
];

/** Families every platform has, or the CSS generics. A theme may list these as fallbacks. */
export const SYSTEM_FONTS = [
  "Arial", "Helvetica", "Georgia", "Consolas", "Courier New", "DejaVu Sans", "DejaVu Sans Mono",
  "DejaVu Serif", "Segoe UI", "Menlo", "SFMono-Regular", "system-ui", "ui-monospace",
  "sans-serif", "serif", "monospace",
];

const CODE_FONT = '"JetBrains Mono", ui-monospace, monospace';

/**
 * `family` when every letter in it is equally wide, else the bundled code font. A skin may
 * use a rounded or condensed font as its "mono" (labels, numbers); a terminal is a grid.
 * Loads the bundled font first: the terminal measures its cells when it opens.
 */
export async function gridFont(family: string): Promise<string> {
  const ctx = document.createElement("canvas").getContext("2d");
  if (family && ctx) {
    await document.fonts.load(`40px ${family}`).catch(() => undefined);
    ctx.font = `40px ${family}`;
    if (Math.abs(ctx.measureText("iiiiiiiiii").width - ctx.measureText("MMMMMMMMMM").width) < 1) return family;
  }
  await document.fonts.load(`40px ${CODE_FONT}`).catch(() => undefined);
  return CODE_FONT;
}

/** The font families named in a CSS font-family list. */
export function familiesOf(list: string): string[] {
  return list
    .split(",")
    .map((f) => f.trim().replace(/^["']|["']$/g, ""))
    .filter(Boolean);
}

/**
 * Families a theme names that it has no right to: not bundled, not a system font, and not
 * one of the theme's own declared files. (Shipped themes declare no files, so for them
 * this is "bundled or system only".)
 */
export function unavailableFonts(tokens: Record<string, string>, declared: string[] = []): string[] {
  const ok = new Set([...BUNDLED_FONTS.map((f) => f.family), ...SYSTEM_FONTS, ...declared].map((f) => f.toLowerCase()));
  const out = new Set<string>();
  for (const [k, v] of Object.entries(tokens)) {
    if (!k.startsWith("--fw-font-") || k === "--fw-font-size") continue;
    for (const f of familiesOf(v)) if (!ok.has(f.toLowerCase())) out.add(f);
  }
  return [...out];
}
