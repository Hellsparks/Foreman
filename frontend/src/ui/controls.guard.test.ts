/**
 * Guard: form controls come from ui/, so they follow the theme.
 *
 * A native `<select>` opens a list the browser draws itself (white on Linux/Windows,
 * whatever the theme), and bare checkboxes, radios and sliders draw the browser's own
 * marks. Outside ui/ use Select, Checkbox, Radio and Range; an input that has to stay
 * bare (a card that is its own label, a tick in a list row) takes `className="ui-mark
 * ui-mark--check|radio"`.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/** frontend/ — glob keys are relative to it ("/src/..."). */
const FRONTEND = (expect.getState().testPath ?? "").replace(/\\/g, "/").replace(/src\/ui\/[^/]+$/, "");
const files = Object.keys(import.meta.glob(["/src/**/*.tsx", "!/src/**/*.test.tsx", "!/src/ui/**"])).map((p) => ({
  path: p,
  text: readFileSync(FRONTEND + p.replace(/^\//, ""), "utf8"),
}));

const line = (text: string, at: number) => text.slice(0, at).split("\n").length;

/** The `<input … />` element around position `at` (attributes can hold `=>`, so not a regex). */
function inputAround(text: string, at: number): string {
  const start = text.lastIndexOf("<input", at);
  const end = text.indexOf("/>", at);
  return start >= 0 && end >= 0 ? text.slice(start, end) : "";
}

describe("themed controls", () => {
  it("finds the source files", () => {
    expect(files.length).toBeGreaterThan(50);
  });

  it("no native <select> outside ui/ (use ui/Select)", () => {
    const bad = files.flatMap(({ path, text }) =>
      [...text.matchAll(/<select\b/g)].map((m) => `${path}:${line(text, m.index ?? 0)}`),
    );
    expect(bad).toEqual([]);
  });

  it("no bare checkbox or radio outside ui/ (use Checkbox / Radio, or the ui-mark class)", () => {
    const bad = files.flatMap(({ path, text }) =>
      [...text.matchAll(/type="(checkbox|radio)"/g)]
        .filter((m) => !/className="[^"]*\bui-mark\b/.test(inputAround(text, m.index ?? 0)))
        .map((m) => `${path}:${line(text, m.index ?? 0)}`),
    );
    expect(bad).toEqual([]);
  });

  it("no bare range slider outside ui/ (use ui/Range)", () => {
    const bad = files.flatMap(({ path, text }) =>
      [...text.matchAll(/type="range"/g)].map((m) => `${path}:${line(text, m.index ?? 0)}`),
    );
    expect(bad).toEqual([]);
  });

  it("no browser-drawn popups outside ui/ (use confirmDialog, SuggestInput, DateField, TimeField, ColourField)", () => {
    const bad = files.flatMap(({ path, text }) =>
      [...text.matchAll(/<datalist\b|type="(?:color|date|time|datetime-local|month|week)"|(?:\bwindow\.|[^.\w])(?:confirm|alert|prompt)\(/g)].map(
        (m) => `${path}:${line(text, m.index ?? 0)}`,
      ),
    );
    expect(bad).toEqual([]);
  });

  it("no hardcoded colours in inline styles (use --fw-* tokens)", () => {
    const bad = files.flatMap(({ path, text }) =>
      [...text.matchAll(/(?:color|background|borderColor|fill|stroke)\w*:\s*["'`](?:#[0-9a-fA-F]{3,8}|rgba?\()/g)].map(
        (m) => `${path}:${line(text, m.index ?? 0)}`,
      ),
    );
    expect(bad).toEqual([]);
  });
});
