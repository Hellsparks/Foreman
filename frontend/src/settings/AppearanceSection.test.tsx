// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import wrayth from "../../public/themes/wrayth.json?raw";
import { announceThemeApplied } from "../theme/events";
import { applyTheme, parseTheme, saveTheme } from "../theme/userTheme";
import AppearanceSection from "./AppearanceSection";

vi.mock("../theme/ThemeSettings", () => ({ default: () => null }));

// In-memory localStorage (this jsdom setup has none).
const mem = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
  clear: () => mem.clear(),
});

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("fw-mode", "light");
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root.render(<AppearanceSection />));
});
afterEach(() => {
  act(() => root.unmount());
  applyTheme(null);
  saveTheme(null);
  document.body.innerHTML = "";
});

const btn = (name: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`) as HTMLButtonElement;
const note = () => host.querySelector('[data-testid="mode-locked"]');
const dark = () => {
  const r = parseTheme(wrayth);
  if (!r.ok) throw new Error(r.errors.join("; "));
  return r.theme;
};
const mode = () => document.documentElement.getAttribute("data-fw-mode");

describe("light/dark toggle with a one-mode theme", () => {
  it("works normally without a theme", () => {
    expect(note()).toBeNull();
    expect(btn("dark mode").disabled).toBe(false);
    act(() => btn("dark mode").click());
    expect(mode()).toBe("dark");
  });

  it("says 'This theme is dark only', disables the toggle and forces dark; light comes back with the theme gone", () => {
    const t = dark();
    act(() => {
      saveTheme(t);
      applyTheme(t);
      announceThemeApplied();
    });
    expect(note()?.textContent).toContain("This theme is dark only");
    expect(btn("light mode").disabled).toBe(true);
    expect(btn("dark mode").disabled).toBe(true);
    expect(btn("dark mode").getAttribute("aria-pressed")).toBe("true");
    expect(mode()).toBe("dark");
    expect(localStorage.getItem("fw-mode")).toBe("light"); // the owner's choice is kept

    act(() => {
      saveTheme(null);
      applyTheme(null);
      announceThemeApplied();
    });
    expect(note()).toBeNull();
    expect(btn("light mode").disabled).toBe(false);
    expect(mode()).toBe("light");
  });
});
