import { describe, expect, it } from "vitest";
import sampleTheme from "../../public/themes/compact-rounded.json?raw";
import wrayth from "../../public/themes/wrayth.json?raw";
import { unavailableFonts } from "./fonts";
import { contrastRatio, contrastWarnings, effectiveMode, lockedMode, lockedModeNote, parseTheme, themeCss, TOKENS } from "./userTheme";

const ok = (text: string) => {
  const r = parseTheme(text);
  if (!r.ok) throw new Error(r.errors.join("; "));
  return r.theme;
};
const errs = (v: unknown) => {
  const r = parseTheme(JSON.stringify(v));
  return r.ok ? [] : r.errors;
};

describe("parseTheme", () => {
  it("accepts a minimal theme", () => {
    const t = ok(JSON.stringify({ name: "x", tokens: { "--fw-radius": "8px" } }));
    expect(t.tokens).toEqual({ "--fw-radius": "8px" });
  });

  it("rejects unknown keys at every level", () => {
    expect(errs({ name: "x", tokens: {}, colours: {} })).toEqual([expect.stringContaining('Unknown key "colours"')]);
    expect(errs({ name: "x", tokens: { "--fw-sans": "Arial" } })).toEqual([expect.stringContaining('Unknown token "--fw-sans"')]);
    expect(errs({ name: "x", tokens: {}, fonts: [{ family: "A", file: "a.woff2", src: "x" }] })).toEqual([
      expect.stringContaining('unknown key "src"'),
    ]);
  });

  it("rejects values that could break out of the declaration", () => {
    expect(errs({ name: "x", tokens: { "--fw-radius": "2px; } body { display:none" } })).toHaveLength(1);
    expect(errs({ name: "x", tokens: { "--fw-font-body": "Arial; } *{color:red" } })).toHaveLength(1);
    expect(errs({ name: "x", tokens: { "--fw-font-body": "url(x)" } })).toHaveLength(1);
    expect(errs({ name: "x", tokens: { "--fw-accent": "red" } })).toHaveLength(1);
    expect(errs({ name: "x", tokens: {}, fonts: [{ family: "A", file: "../secret.key" }] })).toHaveLength(1);
  });

  it("rejects non-JSON and non-objects", () => {
    expect(parseTheme("{").ok).toBe(false);
    expect(parseTheme("[]").ok).toBe(false);
    expect(errs({ tokens: {} })).toEqual([expect.stringContaining('"name"')]);
  });

  it("accepts the shipped test theme", () => {
    const t = ok(sampleTheme);
    for (const k of ["--fw-radius", "--fw-space-2", "--fw-control-h", "--fw-font-body", "--fw-font-mono"]) {
      expect(t.tokens[k]).toBeTruthy();
    }
    expect(t.fonts?.length).toBe(2);
  });
});

describe("themeCss", () => {
  it("emits only known tokens under a selector that beats the scheme rules", () => {
    const css = themeCss({ name: "x", tokens: { "--fw-radius": "8px", "--evil": "1" } });
    expect(css).toContain("html:root[data-fw-theme][data-fw-mode]");
    expect(css).toContain("--fw-radius: 8px;");
    expect(css).not.toContain("--evil");
  });
});

describe("contrast", () => {
  it("matches known WCAG ratios", () => {
    expect(contrastRatio("#000000", "#FFFFFF")).toBeCloseTo(21, 1);
    expect(contrastRatio("#777777", "#FFFFFF")).toBeCloseTo(4.48, 2);
    expect(contrastRatio("rgb(255, 255, 255)", "#fff")).toBeCloseTo(1, 5);
  });

  it("warns (4.5 text, 3 UI) only for pairs the theme touches", () => {
    const resolve = (t: string) => (t === "--fw-background" ? "#FFFFFF" : "#000000");
    expect(contrastWarnings({ "--fw-radius": "4px" }, resolve)).toEqual([]);
    const w = contrastWarnings({ "--fw-text": "#999999" }, resolve);
    expect(w.some((x) => x.includes("text on background") && x.includes("4.5:1"))).toBe(true);
    const f = contrastWarnings({ "--fw-focus": "#CCCCCC" }, resolve);
    expect(f.some((x) => x.includes("focus outline") && x.includes("3:1"))).toBe(true);
  });

  it("ships the Wrayth theme: valid, dark only, readable against its own colours", () => {
    const r = parseTheme(wrayth);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.theme.name).toBe("Wrayth");
    expect(r.theme.modes).toEqual(["dark"]);
    expect(lockedMode(r.theme)).toBe("dark");
    expect(r.theme.tokens["--fw-font-heading"]).toContain("Chakra Petch");
    expect(contrastWarnings(r.theme.tokens, (t) => r.theme.tokens[t] ?? "#000000")).toEqual([]);
  });

  it("shipped themes name only bundled fonts, system fonts, or fonts they declare", () => {
    const files = import.meta.glob("../../public/themes/*.json", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    expect(Object.keys(files).length).toBeGreaterThanOrEqual(2);
    for (const [path, text] of Object.entries(files)) {
      const t = ok(text);
      expect(unavailableFonts(t.tokens, (t.fonts ?? []).map((f) => f.family)), path).toEqual([]);
    }
  });

  it("flags a font that is neither bundled, system nor declared", () => {
    expect(unavailableFonts({ "--fw-font-body": '"Comic Sans MS", Arial, sans-serif', "--fw-font-size": "14px" })).toEqual(["Comic Sans MS"]);
    expect(unavailableFonts({ "--fw-font-body": '"JetBrains Mono", monospace', "--fw-font-heading": "Chakra Petch" })).toEqual([]);
    expect(unavailableFonts({ "--fw-font-body": "My Sans" }, ["My Sans"])).toEqual([]);
  });

  it("a theme may declare itself dark only or light only; the toggle says so", () => {
    const base = { name: "T", tokens: { "--fw-radius": "0" } };
    expect(ok(JSON.stringify({ ...base, modes: ["light"] })).modes).toEqual(["light"]);
    expect(lockedMode(ok(JSON.stringify({ ...base, modes: ["light"] })))).toBe("light");
    expect(lockedMode(ok(JSON.stringify({ ...base, modes: ["light", "dark"] })))).toBeNull();
    expect(lockedMode(ok(JSON.stringify(base)))).toBeNull();
    expect(lockedMode(null)).toBeNull();
    expect(lockedModeNote(ok(wrayth))).toBe("This theme is dark only");
    expect(lockedModeNote(ok(JSON.stringify({ ...base, modes: ["light"] })))).toBe("This theme is light only");
    expect(lockedModeNote(ok(JSON.stringify(base)))).toBeNull();
    // The owner's choice is overridden only while a one-mode theme is on.
    expect(effectiveMode("light", ok(wrayth))).toBe("dark");
    expect(effectiveMode("light", null)).toBe("light");
    for (const bad of [[], ["sepia"], ["dark", "dark"], "dark", ["light", "dark", "dark"]]) {
      expect(errs({ ...base, modes: bad }).join(" ")).toContain('"modes"');
    }
  });

  it("emits the heading font rule only for a theme that sets one", () => {
    expect(themeCss(ok(wrayth))).toContain("font-family: var(--fw-font-heading) !important");
    expect(themeCss(ok(sampleTheme))).not.toContain("--fw-font-heading");
  });

  it("covers every colour token in the catalogue with a valid kind", () => {
    expect(Object.values(TOKENS).every((s) => ["length", "number", "font", "color"].includes(s.kind))).toBe(true);
  });
});
