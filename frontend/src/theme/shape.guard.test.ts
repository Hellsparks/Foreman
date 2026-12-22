import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/* A skin can only round what has a border-radius. Everything that draws a full frame must
   set one: in its own CSS, in its inline style, or by being listed in theme/shape.css. */

/** frontend/ — glob keys are relative to it ("/src/..."). */
const FRONTEND = (expect.getState().testPath ?? "").replace(/\\/g, "/").replace(/src\/theme\/[^/]+$/, "");
const read = (paths: Record<string, unknown>) =>
  Object.keys(paths).map((path) => ({ path, text: readFileSync(FRONTEND + path.replace(/^\//, ""), "utf8") }));
const sheets = read(import.meta.glob(["/src/**/*.css", "!/src/design/**"]));
const components = read(import.meta.glob(["/src/**/*.tsx", "!/src/**/*.test.tsx"]));

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** Innermost `selector { body }` pairs; at-rules drop out because their body has braces. */
function rules(css: string): { selector: string; body: string }[] {
  return [...strip(css).matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ selector: m[1]!.trim(), body: m[2]! }));
}

/** Last class name of each comma-separated selector: the element the rule styles. */
function subjects(selector: string): string[] {
  return selector.split(",").flatMap((one) => {
    const last = one.trim().split(/[\s>+~]+/).pop() ?? "";
    return [...last.replace(/::?[a-z-]+(\([^)]*\))?/g, "").matchAll(/\.([\w-]+)/g)].map((m) => m[1]!).slice(0, 1);
  });
}

const FRAME = /(?:^|[;\s])border:(?!\s*(?:none|0|inherit)\b)/;

/** Framed on purpose without a radius, with the reason. */
const SQUARE: Record<string, string> = {
  "ui-mark": "rounded by its --check and --radio variants",
};

describe("every framed element can be rounded by a skin", () => {
  it("in stylesheets", () => {
    const rounded = new Set<string>();
    const framed = new Map<string, string>();
    for (const { path, text: css } of sheets) {
      if (path.endsWith("shape.css")) {
        for (const m of strip(css).matchAll(/\.([\w-]+)/g)) rounded.add(m[1]!);
        continue;
      }
      for (const { selector, body } of rules(css)) {
        const names = subjects(selector);
        if (/border(-[a-z-]+)?-radius:/.test(body)) names.forEach((n) => rounded.add(n));
        if (FRAME.test(body)) names.forEach((n) => framed.has(n) || framed.set(n, path));
      }
    }
    expect(framed.size).toBeGreaterThan(100);
    const missing = [...framed].filter(([name]) => {
      const base = name.replace(/--[\w-]+$/, "");
      return !rounded.has(name) && !rounded.has(base) && !(name in SQUARE);
    });
    expect(missing.map(([name, path]) => `.${name} (${path})`)).toEqual([]);
  });

  it("in inline styles", () => {
    const bad: string[] = [];
    expect(components.length).toBeGreaterThan(50);
    for (const { path, text } of components) {
      for (const m of text.matchAll(/\bborder:\s*["'`](?!none|0\b)/g)) {
        // The object literal around it: back to the unmatched "{", on to its "}".
        let start = m.index;
        for (let depth = 0; start > 0; start--) {
          if (text[start] === "}") depth++;
          else if (text[start] === "{" && depth-- === 0) break;
        }
        let end = m.index;
        for (let depth = 0; end < text.length; end++) {
          if (text[end] === "{") depth++;
          else if (text[end] === "}" && depth-- === 0) break;
        }
        if (!/borderRadius|\.\.\./.test(text.slice(start, end))) {
          bad.push(`${path}:${text.slice(0, m.index).split("\n").length}`);
        }
      }
    }
    expect(bad).toEqual([]);
  });
});
