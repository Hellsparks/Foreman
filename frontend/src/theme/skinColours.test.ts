import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { hexToHsl, hexToHsv, hslToHex, hsvToHex, normalHex } from "../ui/colourLogic";
import { ACCENT_PRESETS, BACKGROUND_PRESETS, coloured, savedColours, saveColours, STANDARD_ID } from "./skinColours";
import { BUILTIN_SKINS } from "./skins";
import { contrastWarnings, parseTheme, tokensFor, type ThemeMode } from "./userTheme";

const mem = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
  removeItem: (k: string) => void mem.delete(k),
});

const SRC = (expect.getState().testPath ?? "").replace(/\\/g, "/").replace(/theme\/[^/]+$/, "");
const tokensCss = readFileSync(`${SRC}design/tokens.css`, "utf8");
/** A scheme's own colours, read from tokens.css. */
const scheme = (name: string, mode: ThemeMode): Record<string, string> => {
  const body = tokensCss.split(`:root[data-fw-theme="${name}"][data-fw-mode="${mode}"] {`)[1]!.split("}")[0]!;
  return Object.fromEntries([...body.matchAll(/(--fw-[\w-]+):\s*(#[0-9a-fA-F]{6})/g)].map((m) => [m[1]!, m[2]!]));
};
const SCHEMES = ["fieldwork", "vector", "foundry", "olive"];
const MODES: ThemeMode[] = ["light", "dark"];
const bubble = BUILTIN_SKINS.find((b) => b.id === "builtin:bubble")!.theme;

// All round the wheel, pale to dark, plus the awkward ends.
const PICKS = [
  "#000000", "#FFFFFF", "#808080", "#FFFF00", "#0000FF", "#00FF00", ...ACCENT_PRESETS, ...BACKGROUND_PRESETS,
  ...[0, 45, 90, 135, 180, 225, 270, 315].flatMap((h) => [15, 50, 85].flatMap((l) => [30, 100].map((s) => hslToHex({ h, s, l })))),
];

describe("colour arithmetic", () => {
  it("round-trips every pick", () => {
    for (const c of PICKS) {
      expect(hsvToHex(hexToHsv(c))).toBe(c);
      expect(hslToHex(hexToHsl(c))).toBe(c);
    }
  });
  it("reads what people type", () => {
    expect(normalHex(" f80 ")).toBe("#FF8800");
    expect(normalHex("#5c6bc8")).toBe("#5C6BC8");
    expect(normalHex("5c6b")).toBeNull();
    expect(normalHex("red")).toBeNull();
  });
});

describe("your colours on a skin", () => {
  it("nothing picked: the skin as it is", () => {
    expect(coloured(null, {})).toBeNull();
    expect(coloured(bubble, {})).toBe(bubble);
  });

  it("any pick stays readable, on every scheme and Bubble, light and dark", () => {
    const bad: string[] = [];
    const check = (accent: string | undefined, background: string | undefined) => {
      for (const mode of MODES) {
        const std = tokensFor(coloured(null, { accent, background })!, mode);
        for (const s of SCHEMES) {
          const base = scheme(s, mode);
          for (const w of contrastWarnings(std, (t) => base[t] ?? "")) bad.push(`${s} ${mode} ${accent} ${background}: ${w}`);
        }
        for (const w of contrastWarnings(tokensFor(coloured(bubble, { accent, background })!, mode), () => "")) bad.push(`bubble ${mode} ${accent} ${background}: ${w}`);
      }
    };
    for (const p of PICKS) {
      check(p, undefined);
      check(undefined, p);
      for (const q of ["#000000", "#FFFFFF", "#0000FF", "#FFFF00", "#E0457B"]) check(p, q);
    }
    expect([...new Set(bad)]).toEqual([]);
  });

  it("the result is a valid skin file and keeps the rest of the skin", () => {
    const t = coloured(bubble, { accent: "#E0457B" })!;
    expect(parseTheme(JSON.stringify(t))).toMatchObject({ ok: true });
    expect(t.css).toBe(bubble.css);
    expect(t.tokens).toEqual(bubble.tokens);
    expect(t.light!["--fw-background"]).toBe(bubble.light!["--fw-background"]);
    expect(t.light!["--fw-accent"]).toBe("#E0457B"); // readable as picked: left alone
  });

  it("remembers colours per skin, ignores junk, and leaves nothing after a reset", () => {
    saveColours(STANDARD_ID, { accent: "#e0457b" });
    saveColours("builtin:bubble", { background: "#FBEFF4" });
    expect(savedColours(STANDARD_ID)).toEqual({ accent: "#E0457B" });
    expect(savedColours("builtin:bubble")).toEqual({ background: "#FBEFF4" });
    saveColours(STANDARD_ID, {});
    saveColours("builtin:bubble", {});
    expect(mem.size).toBe(0);
    mem.set("fw-skin-colours", '{"builtin:bubble":{"accent":"red; }"}}');
    expect(savedColours("builtin:bubble")).toEqual({});
    mem.set("fw-skin-colours", "nope");
    expect(savedColours("builtin:bubble")).toEqual({});
  });
});
