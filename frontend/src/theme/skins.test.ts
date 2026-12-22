import { describe, expect, it } from "vitest";
import { unavailableFonts } from "./fonts";
import { BUILTIN_SKINS, isBuiltin } from "./skins";
import { contrastWarnings, cssProblem, parseTheme, themeCss, tokensFor, TOKENS } from "./userTheme";

const ok = (v: unknown) => {
  const r = parseTheme(JSON.stringify(v));
  if (!r.ok) throw new Error(r.errors.join("; "));
  return r.theme;
};
const errs = (v: unknown) => {
  const r = parseTheme(JSON.stringify(v));
  return r.ok ? [] : r.errors;
};

describe("per-mode colours and skin CSS", () => {
  it("light/dark take colour tokens only, and the CSS gives each mode its own block", () => {
    const t = ok({ name: "S", tokens: { "--fw-radius": "4px" }, light: { "--fw-accent": "#112233" }, dark: { "--fw-accent": "#AABBCC" } });
    expect(tokensFor(t, "dark")).toEqual({ "--fw-radius": "4px", "--fw-accent": "#AABBCC" });
    const css = themeCss(t);
    expect(css).toContain('html:root[data-fw-theme][data-fw-mode="light"] {\n  --fw-accent: #112233;');
    expect(css).toContain('html:root[data-fw-theme][data-fw-mode="dark"] {\n  --fw-accent: #AABBCC;');
    // The mode blocks come after the shared one (same specificity: later wins).
    expect(css.indexOf("--fw-radius")).toBeLessThan(css.indexOf('data-fw-mode="light"'));
    expect(errs({ name: "S", tokens: {}, dark: { "--fw-radius": "2px" } }).join(" ")).toContain("not a colour token");
    expect(errs({ name: "S", tokens: {}, dark: { "--fw-accent": "red" } }).join(" ")).toContain("hex colour");
    expect(errs({ name: "S", tokens: {}, light: [] }).join(" ")).toContain('"light"');
  });

  it("CSS may not load anything from another host", () => {
    expect(cssProblem(".x { color: var(--fw-text) }")).toBeNull();
    expect(cssProblem("@font-face { src: url(/theme/fonts/a.woff2) }")).toBeNull();
    expect(cssProblem('.x { background: url("data:image/svg+xml;utf8,<svg/>") }')).toBeNull();
    expect(cssProblem("@import 'x.css';")).toContain("@import");
    expect(cssProblem(".x { background: url(https://example.com/a.png) }")).toContain("other hosts");
    expect(cssProblem(".x { background: url( '//example.com/a.png') }")).toContain("other hosts");
    expect(errs({ name: "S", tokens: {}, css: "@import url(x)" }).join(" ")).toContain("@import");
    expect(errs({ name: "S", tokens: {}, css: 3 }).join(" ")).toContain('"css"');
    expect(ok({ name: "S", tokens: {}, css: "  " }).css).toBeUndefined();
  });
});

describe("corner radii", () => {
  it("panels, menus, rows and chips take --fw-radius unless the skin sets them", () => {
    const one = themeCss(ok({ name: "S", tokens: { "--fw-radius": "8px" } }));
    for (const k of ["panel", "overlay", "item", "chip"]) expect(one).toContain(`--fw-radius-${k}: var(--fw-radius);`);
    const own = themeCss(ok({ name: "S", tokens: { "--fw-radius": "8px", "--fw-radius-panel": "20px" } }));
    expect(own).toContain("--fw-radius-panel: 20px;");
    expect(own).not.toContain("--fw-radius-panel: var(--fw-radius);");
    expect(themeCss(ok({ name: "S", tokens: { "--fw-accent": "#112233" } }))).not.toContain("--fw-radius");
  });
});

describe("built-in skins", () => {
  it("are Bubble and the four slicers', each with light and dark colours and its own CSS", () => {
    expect(BUILTIN_SKINS.map((s) => s.theme.name)).toEqual(["Bubble","Orca-style", "Bambu-style", "Prusa-style", "Cura-style"]);
    for (const s of BUILTIN_SKINS) {
      expect(isBuiltin(s.id)).toBe(true);
      expect(s.theme.css, s.id).toBeTruthy();
      // Every colour set in both modes, so nothing leaks through from the scheme underneath.
      const colours = Object.keys(TOKENS).filter((k) => TOKENS[k].kind === "color");
      expect(Object.keys(s.theme.light!).sort(), `${s.id} light`).toEqual([...colours].sort());
      expect(Object.keys(s.theme.dark!).sort(), `${s.id} dark`).toEqual([...colours].sort());
    }
    expect(isBuiltin("orca")).toBe(false);
  });

  it("parse as theme files (so Export → Import round-trips) and pass every contrast check in both modes", () => {
    for (const s of BUILTIN_SKINS) {
      const t = ok(s.theme);
      expect(t).toEqual(s.theme);
      for (const mode of ["light", "dark"] as const) {
        const tokens = tokensFor(t, mode);
        expect(contrastWarnings(tokens, (k) => tokens[k] ?? "#000000"), `${s.id} ${mode}`).toEqual([]);
      }
      expect(unavailableFonts(t.tokens), s.id).toEqual([]);
      expect(cssProblem(t.css!), s.id).toBeNull();
    }
  });
});
