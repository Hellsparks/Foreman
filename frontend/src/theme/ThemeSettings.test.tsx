// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { applyTheme, saveTheme } from "./userTheme";

// In-memory localStorage (this jsdom setup has none).
const mem = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
  clear: () => mem.clear(),
});

// jsdom has no font loading; a skin with its own mono font waits for it.
Object.defineProperty(document, "fonts", { value: { ready: Promise.resolve(), add: () => undefined, delete: () => undefined } });

// The server's skin list, in memory.
const server = vi.hoisted(() => ({ skins: [] as { id: string; theme: Record<string, unknown> }[], n: 0 }));
vi.mock("../api/themes", () => ({
  themesApi: {
    list: vi.fn(async () => server.skins.map((s) => ({ ...s }))),
    create: vi.fn(async (theme: Record<string, unknown>) => {
      const s = { id: `skin-${++server.n}`, theme };
      server.skins.push(s);
      return s;
    }),
    replace: vi.fn(async (id: string, theme: Record<string, unknown>) => {
      const s = server.skins.find((x) => x.id === id)!;
      s.theme = theme;
      return s;
    }),
    remove: vi.fn(async (id: string) => {
      server.skins = server.skins.filter((x) => x.id !== id);
    }),
  },
}));
vi.mock("./LongestLabels", () => ({ default: () => null }));

import { themesApi } from "../api/themes";
import { coloured } from "./skinColours";
import ThemeSettings from "./ThemeSettings";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
const flush = () => act(async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); });
const render = async () => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  act(() => root.render(<ThemeSettings />));
  await flush();
};
const names = () => [...host.querySelectorAll(".ths__skin b")].map((b) => b.textContent);
const radio = (name: string) =>
  [...host.querySelectorAll<HTMLLIElement>(".ths__skin")].find((li) => li.querySelector("b")?.textContent === name)!.querySelector("input")!;
const skinCss = () => document.getElementById("fw-skin-css")?.textContent ?? null;

beforeEach(() => {
  mem.clear();
  mem.set("fw-mode", "dark");
  server.skins = [{ id: "mine", theme: { name: "Mine", tokens: { "--fw-radius": "8px" }, css: ".mine { color: var(--fw-text) }" } }];
  server.n = 0;
  vi.clearAllMocks();
});
afterEach(() => {
  act(() => root.unmount());
  applyTheme(null);
  saveTheme(null);
  document.body.innerHTML = "";
});

describe("skin list", () => {
  it("shows the scheme, the built-in skins and the saved ones", async () => {
    await render();
    expect(names()).toEqual(["Fieldwork (built in)", "Bubble","Orca-style", "Bambu-style", "Prusa-style", "Cura-style", "Mine"]);
    expect(radio("Fieldwork (built in)").checked).toBe(true);
  });

  it("picking a skin applies its tokens and CSS and remembers which one; switching back needs no import", async () => {
    await render();
    act(() => radio("Orca-style").click());
    await flush();
    expect(mem.get("fw-user-theme-id")).toBe("builtin:orca");
    expect(skinCss()).toContain("Orca-style");
    expect(document.getElementById("fw-user-theme")?.textContent).toContain('[data-fw-mode="light"]');

    act(() => radio("Mine").click());
    await flush();
    expect(mem.get("fw-user-theme-id")).toBe("mine");
    expect(skinCss()).toContain(".mine");

    act(() => radio("Fieldwork (built in)").click());
    await flush();
    expect(mem.get("fw-user-theme")).toBeUndefined();
    expect(skinCss()).toBeNull();
    expect(document.getElementById("fw-user-theme")).toBeNull();
  });

  it("a theme applied before skins were saved goes into the list once", async () => {
    saveTheme({ name: "Old", tokens: { "--fw-radius": "3px" } });
    await render();
    expect(themesApi.create).toHaveBeenCalledTimes(1);
    expect(mem.get("fw-user-theme-id")).toBe("skin-1");
    expect(names()).toContain("Old");
    expect(radio("Old").checked).toBe(true);
  });

  it("imports a .json with its .css, saves it and applies it; the same name again updates it", async () => {
    await render();
    const input = host.querySelector<HTMLInputElement>('[data-testid="theme-file"]')!;
    const pick = async (files: File[]) => {
      Object.defineProperty(input, "files", { value: files, configurable: true });
      act(() => input.dispatchEvent(new Event("change", { bubbles: true })));
      await flush();
    };
    // jsdom's File has no text(): the component needs only name, type and text().
    const file = (body: string, name: string, type = "") => ({ name, type, text: async () => body }) as unknown as File;
    const json = (radius: string) => file(JSON.stringify({ name: "New", tokens: { "--fw-radius": radius } }), "new.json", "application/json");
    await pick([json("5px"), file(".new { color: var(--fw-accent) }", "new.css", "text/css")]);
    expect(themesApi.create).toHaveBeenCalledWith(expect.objectContaining({ name: "New", css: ".new { color: var(--fw-accent) }" }));
    expect(skinCss()).toContain(".new");
    expect(radio("New").checked).toBe(true);

    await pick([json("6px")]);
    expect(themesApi.replace).toHaveBeenCalledWith("skin-1", expect.objectContaining({ tokens: { "--fw-radius": "6px" } }));
    expect(names().filter((n) => n === "New")).toHaveLength(1);

    await pick([json("7px"), file("@import url(https://x/y.css);", "bad.css")]);
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("@import");
  });

  it("deleting the applied skin goes back to the scheme", async () => {
    await render();
    act(() => radio("Mine").click());
    await flush();
    const del = host.querySelector<HTMLButtonElement>('button[aria-label="Delete Mine"]')!;
    act(() => del.click());
    await flush();
    expect(themesApi.remove).toHaveBeenCalledWith("mine");
    expect(names()).not.toContain("Mine");
    expect(radio("Fieldwork (built in)").checked).toBe(true);
    expect(skinCss()).toBeNull();
  });

  it("your own colours: on the standard look and Bubble only, kept per skin, gone after Reset", async () => {
    await render();
    const button = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label^="${label}"]`);
    const pickAccent = async (skin: string, hex: string) => {
      act(() => button(`${skin} accent`)!.click());
      act(() => document.querySelector<HTMLButtonElement>(`.ui-colour__preset[aria-label="${hex}"]`)!.click());
      await flush();
      act(() => button(`${skin} accent`)!.click());
    };
    const css = () => document.getElementById("fw-user-theme")?.textContent ?? "";

    const pink = coloured(null, { accent: "#E0457B" })!.dark!["--fw-accent"];
    await pickAccent("Fieldwork (built in)", "#E0457B");
    expect(css()).toContain(`--fw-accent: ${pink}`);
    expect(mem.get("fw-user-theme-id")).toBe("builtin:fieldwork");
    expect(radio("Fieldwork (built in)").checked).toBe(true);
    expect(themesApi.create).not.toHaveBeenCalled();

    act(() => radio("Orca-style").click());
    await flush();
    expect(document.querySelector(".ths__colours")).toBeNull();

    act(() => radio("Bubble").click());
    await flush();
    expect(css()).toContain("--fw-accent: #5C6BC8");
    await pickAccent("Bubble", "#2F7FD1");
    expect(css()).toContain("--fw-accent: #2F7FD1");
    expect(mem.get("fw-user-theme-id")).toBe("builtin:bubble");

    act(() => radio("Fieldwork (built in)").click());
    await flush();
    expect(css()).toContain(`--fw-accent: ${pink}`);
    act(() => button("Reset Fieldwork (built in) colours")!.click());
    await flush();
    expect(mem.get("fw-user-theme")).toBeUndefined();
    expect(document.getElementById("fw-user-theme")).toBeNull();
    expect(radio("Fieldwork (built in)").checked).toBe(true);
  });

  it("built-ins can be duplicated, not deleted", async () => {
    await render();
    expect(host.querySelector('button[aria-label="Delete Orca-style"]')).toBeNull();
    act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Duplicate Orca-style"]')!.click());
    await flush();
    expect(themesApi.create).toHaveBeenCalledWith(expect.objectContaining({ name: "Orca-style copy" }));
    expect(names()).toContain("Orca-style copy");
  });
});
