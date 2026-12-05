// @vitest-environment jsdom
/**
 * Window chrome guard (see CLAUDE.md: window chrome is protected).
 *
 * If one of these fails after a layout change, fix the layout, not the test.
 * They pin what KDE Wayland needs: a drag that starts inside the title bar's
 * mousedown, never from a control, and 8 resize zones above every page layer.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";

/** frontend/ — glob keys below are relative to it ("/src/..."). Under jsdom,
 *  import.meta.url is not a file: URL, so this comes from vitest's own test path. */
const FRONTEND = (expect.getState().testPath ?? "").replace(/\\/g, "/").replace(/src\/shell\/window\/[^/]+$/, "");
const read = (rel: string) => readFileSync(FRONTEND + rel.replace(/^\//, ""), "utf8");
const capabilityRaw = read("../crates/foreman-desktop/capabilities/default.json");

const win = vi.hoisted(() => {
  // IS_TAURI is read once at import time.
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  (globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
  return {
    maximized: false,
    startDragging: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    startResizeDragging: vi.fn(async (_dir: string) => {}),
    minimize: vi.fn(async () => {}),
    close: vi.fn(async () => {}),
  };
});

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    ...win,
    isMaximized: async () => win.maximized,
    onResized: async () => () => {},
  }),
}));
// TopBar's non-chrome dependencies: stubbed so only the bar's own markup renders.
vi.mock("../../attention/AttentionBell", () => ({ default: () => null }));
vi.mock("../../filament/policy", () => ({ useFilament: () => ({ spools: true }) }));
vi.mock("../../desktop/route", () => ({ useRoute: () => null }));
vi.mock("../../hooks/useMediaQuery", () => ({ usePhone: () => false }));
vi.mock("../../api/client", () => ({ api: {} }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => {}) }));

import TopBar from "../TopBar";
import NativeUiWindow from "../../nativeUi/NativeUiWindow";
import { AuthShell } from "../../auth/AuthScreens";
import { IS_TAURI, NO_DRAG, RESIZE_ZONES, ResizeEdges, onTitleBarMouseDown } from "./index";

// ── CSS helpers ────────────────────────────────────────────────────────────

interface CssRule {
  selector: string;
  decls: Map<string, string>;
  media: string;
  file: string;
}

/** Flat rules with the @media they sit in. Enough for our own hand-written CSS. */
function parseCss(src: string, file: string): CssRule[] {
  const text = src.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules: CssRule[] = [];
  const stack: string[] = [];
  let pos = 0;
  while (pos < text.length) {
    const open = text.indexOf("{", pos);
    const close = text.indexOf("}", pos);
    if (close === -1 && open === -1) break;
    if (open !== -1 && (close === -1 || open < close)) {
      const prelude = text.slice(pos, open).replace(/^[\s\S]*;/, "").trim();
      if (prelude.startsWith("@")) {
        stack.push(prelude);
        pos = open + 1;
      } else {
        const end = text.indexOf("}", open);
        const decls = new Map<string, string>();
        for (const d of text.slice(open + 1, end).split(";")) {
          const i = d.indexOf(":");
          if (i > 0) decls.set(d.slice(0, i).trim().toLowerCase(), d.slice(i + 1).replace("!important", "").trim());
        }
        rules.push({ selector: prelude, decls, media: stack.join(" "), file });
        pos = end + 1;
      }
    } else {
      stack.pop();
      pos = close + 1;
    }
  }
  return rules;
}

// Globs only for the file list (lazy, never loaded); contents come from disk.
const readAll = (paths: string[]) => Object.fromEntries(paths.map((p) => [p, read(p)]));
const cssFiles = readAll(Object.keys(import.meta.glob(["/src/**/*.css", "!/src/design/**"])));
const tsxFiles = readAll(Object.keys(import.meta.glob(["/src/**/*.tsx", "!/src/**/*.test.tsx"])));
const allRules = Object.entries(cssFiles).flatMap(([f, src]) => parseCss(src, f));

const PHONE_MEDIA = "max-width: 759px";
const isZero = (v: string | undefined) => v !== undefined && /^0(px)?$/.test(v);

// ── DOM helpers ────────────────────────────────────────────────────────────

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.clearAllMocks();
  win.maximized = false;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

async function render(node: React.ReactNode) {
  await act(async () => {
    root.render(node);
  });
}

function press(el: Element, detail = 1, button = 0) {
  act(() => {
    el.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button, detail }));
  });
}

const NATIVE_UI = { printerId: 7, printerName: "Sim", kind: "Mainsail", url: "http://192.0.2.11/" };
const renderNativeUi = () => render(<NativeUiWindow params={NATIVE_UI} />);

const renderTopBar = () =>
  render(
    <MemoryRouter>
      <TopBar connectionState="connected" />
    </MemoryRouter>,
  );

// ── Title bar ──────────────────────────────────────────────────────────────

describe("title bar drag", () => {
  it("runs as the Tauri app in these tests", () => {
    expect(IS_TAURI).toBe(true);
  });

  it("main title bar: one drag per press from the bar and its spacer", async () => {
    await renderTopBar();
    const bar = host.querySelector("header.topbar");
    const spacer = host.querySelector(".topbar__spacer");
    expect(bar).not.toBeNull();
    expect(spacer).not.toBeNull();
    press(bar!);
    press(spacer!);
    expect(win.startDragging).toHaveBeenCalledTimes(2);
    expect(win.toggleMaximize).not.toHaveBeenCalled();
  });

  it("main title bar: second press of a double-click maximizes instead of dragging", async () => {
    await renderTopBar();
    press(host.querySelector(".topbar__spacer")!, 2);
    expect(win.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it("main title bar: right and middle button never drag", async () => {
    await renderTopBar();
    press(host.querySelector(".topbar__spacer")!, 1, 1);
    press(host.querySelector(".topbar__spacer")!, 1, 2);
    expect(win.startDragging).not.toHaveBeenCalled();
  });

  it("sign-in title bar drags and double-click maximizes", async () => {
    await render(<AuthShell label="test" crumb="Sign in" />);
    const brand = host.querySelector(".auth__frame .auth__brand-name");
    expect(brand).not.toBeNull();
    press(brand!);
    expect(win.startDragging).toHaveBeenCalledTimes(1);
    press(brand!, 2);
    expect(win.toggleMaximize).toHaveBeenCalledTimes(1);
  });

  it("native-UI popup title bar drags from the bar, its title and spacer; double-click maximizes", async () => {
    await renderNativeUi();
    const bar = host.querySelector("header.native-ui__bar");
    expect(bar).not.toBeNull();
    for (const sel of ["header.native-ui__bar", ".native-ui__title", ".native-ui__printer", ".native-ui__spacer"]) {
      press(host.querySelector(sel)!);
    }
    expect(win.startDragging).toHaveBeenCalledTimes(4);
    press(host.querySelector(".native-ui__spacer")!, 2);
    expect(win.toggleMaximize).toHaveBeenCalledTimes(1);
    press(host.querySelector(".native-ui__spacer")!, 1, 2);
    expect(win.startDragging).toHaveBeenCalledTimes(4);
  });

  it("native-UI popup has the window buttons, wired to its own window", async () => {
    await renderNativeUi();
    const click = (label: string) => {
      const b = host.querySelector<HTMLButtonElement>(`header.native-ui__bar button[aria-label='${label}']`);
      expect(b, label).not.toBeNull();
      act(() => b!.click());
    };
    click("Minimize");
    click("Maximize or restore");
    click("Close");
    expect(win.minimize).toHaveBeenCalledTimes(1);
    expect(win.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(win.close).toHaveBeenCalledTimes(1);
  });

  it("no control inside any title bar starts a drag", async () => {
    for (const ui of [
      <MemoryRouter key="top"><TopBar connectionState="connected" /></MemoryRouter>,
      <AuthShell key="auth" label="test" crumb="Sign in" />,
      <NativeUiWindow key="native" params={NATIVE_UI} />,
    ]) {
      await render(ui);
      const controls = host.querySelectorAll(NO_DRAG);
      expect(controls.length).toBeGreaterThan(0);
      for (const c of controls) press(c);
      // Pressing an icon inside a button is still pressing the button.
      for (const svg of host.querySelectorAll("button svg")) press(svg);
      expect(win.startDragging).not.toHaveBeenCalled();
      expect(win.toggleMaximize).not.toHaveBeenCalled();
    }
  });

  it.each([
    ["button", "<button>x</button>"],
    ["link", "<a href='#'>x</a>"],
    ["input", "<input />"],
    ["select", "<select><option>x</option></select>"],
    ["textarea", "<textarea></textarea>"],
    ["label", "<label>x</label>"],
    ["tab", "<div role='tab'>x</div>"],
    ["menu", "<div role='menu'>x</div>"],
    ["menuitem", "<div role='menuitem'>x</div>"],
    ["contenteditable", "<div contenteditable='true'>x</div>"],
    ["data-no-drag", "<div data-no-drag>x</div>"],
  ])("handler ignores a press on a %s (or anything inside it)", (_name, html) => {
    const bar = document.createElement("header");
    bar.innerHTML = html;
    const target = bar.firstElementChild!;
    const inner = document.createElement("span");
    target.appendChild(inner);
    for (const t of [target, inner]) {
      const preventDefault = vi.fn();
      onTitleBarMouseDown({ button: 0, detail: 1, target: t, preventDefault } as never);
      onTitleBarMouseDown({ button: 0, detail: 2, target: t, preventDefault } as never);
      expect(preventDefault).not.toHaveBeenCalled();
    }
    expect(win.startDragging).not.toHaveBeenCalled();
    expect(win.toggleMaximize).not.toHaveBeenCalled();
  });

  it("the drag spacer is a plain, growing child of the bar", async () => {
    await renderTopBar();
    const spacer = host.querySelector<HTMLElement>("header.topbar > .topbar__spacer");
    expect(spacer).not.toBeNull();
    expect(spacer!.matches(NO_DRAG)).toBe(false);
    expect(spacer!.closest(NO_DRAG)).toBeNull();
    expect(spacer!.style.flex).toMatch(/^1/);
  });
});

// ── Nothing covers the title bar ───────────────────────────────────────────

describe("title bar drag area stays uncovered", () => {
  /**
   * Full-window layers that may sit over the title bar. Each is reviewed:
   * a modal scrim (only while a dialog is open) or a view with its own title bar.
   */
  const OVERLAY_ALLOW = new Set([
    ".connect__overlay", // LostView: renders its own AuthShell title bar
    ".cancel-dialog-overlay", // modal scrim while the cancel dialog is open
    ".lp-scrim", // modal scrim while the project picker is open
    ".edge-scrim", // phone only: edge panel open
    ".phone-sheet__scrim", // phone only: More sheet open
    ".ui-pop--sheet", // phone only: popover as full sheet
  ]);

  it("no unreviewed fixed layer spans the top of the window", () => {
    const offenders = allRules
      // Fixed layers, plus rules that only re-place an element (no position of their own,
      // e.g. a media-query override of a fixed popover). Absolute layers stay inside their box.
      .filter((r) => r.decls.get("position") === "fixed" || !r.decls.has("position"))
      .filter((r) => {
        const d = r.decls;
        const inset = d.get("inset")?.split(/\s+/);
        const insetTopFull =
          inset !== undefined &&
          isZero(inset[0]) &&
          isZero(inset[1] ?? inset[0]) &&
          isZero(inset[3] ?? inset[1] ?? inset[0]);
        const width = d.get("width");
        const fullWidth = (isZero(d.get("left")) && isZero(d.get("right"))) || width === "100%" || width === "100vw";
        return insetTopFull || (isZero(d.get("top")) && fullWidth);
      })
      .filter((r) => !r.selector.split(",").every((s) => OVERLAY_ALLOW.has(s.trim()) || s.trim().startsWith(".resize-edge")))
      .map((r) => `${r.file}: ${r.selector}`);
    expect(offenders).toEqual([]);
  });

  it("on desktop, no title bar child grows to fill the bar except capped search and the spacer", () => {
    const GROW_ALLOW = new Set([".topbar__search", ".topbar__search-input"]);
    const offenders = allRules
      .filter((r) => !r.media.includes(PHONE_MEDIA))
      .filter((r) => /\.topbar__|\.topbar\s/.test(r.selector))
      .filter((r) => {
        const d = r.decls;
        const flex = d.get("flex");
        const grows = (flex !== undefined && /^[1-9]/.test(flex)) || /^[1-9]/.test(d.get("flex-grow") ?? "");
        const full = d.get("width") === "100%" || d.get("width") === "100vw";
        return grows || full;
      })
      .filter((r) => !GROW_ALLOW.has(r.selector))
      .map((r) => `${r.file}: ${r.selector}`);
    expect(offenders).toEqual([]);
    // The search field shares the free space with the spacer only up to its cap.
    const search = allRules.find((r) => r.selector === ".topbar__search" && !r.media);
    expect(search?.decls.get("max-width")).toBeTruthy();
  });
});

// ── Resize zones ───────────────────────────────────────────────────────────

describe("resize zones", () => {
  const CLASSES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

  it("all 8 directions exist", () => {
    expect(RESIZE_ZONES.map(([, c]) => c).sort()).toEqual([...CLASSES].sort());
    expect(new Set(RESIZE_ZONES.map(([d]) => d))).toEqual(
      new Set(["North", "South", "East", "West", "NorthEast", "NorthWest", "SouthEast", "SouthWest"]),
    );
  });

  it("render 8 zones, each starting a resize in its own direction", async () => {
    await render(<ResizeEdges />);
    for (const [dir, cls] of RESIZE_ZONES) {
      const el = host.querySelector(`.resize-edge.resize-edge--${cls}`);
      expect(el, cls).not.toBeNull();
      press(el!);
      expect(win.startResizeDragging).toHaveBeenLastCalledWith(dir);
    }
    expect(win.startResizeDragging).toHaveBeenCalledTimes(8);
  });

  it("are hidden while maximized", async () => {
    win.maximized = true;
    await render(<ResizeEdges />);
    expect(host.querySelectorAll(".resize-edge").length).toBe(0);
  });

  it("are mounted by the app root in the desktop app", () => {
    expect(tsxFiles["/src/App.tsx"]).toMatch(/<ResizeEdges\s*\/>/);
  });

  it("are mounted in the native-UI popup window, above its iframe", async () => {
    await renderNativeUi();
    expect(host.querySelectorAll(".resize-edge").length).toBe(8);
    for (const [dir, cls] of RESIZE_ZONES) {
      press(host.querySelector(`.resize-edge--${cls}`)!);
      expect(win.startResizeDragging).toHaveBeenLastCalledWith(dir);
    }
    // The iframe is a normal in-flow child; the fixed zones sit above it (z-index test below).
    const frame = host.querySelector("iframe.native-ui__frame");
    expect(frame?.getAttribute("src")).toBe(NATIVE_UI.url);
  });

  it("are hidden in the native-UI popup while it is maximized", async () => {
    win.maximized = true;
    await renderNativeUi();
    expect(host.querySelectorAll(".resize-edge").length).toBe(0);
  });

  it("each zone is fixed, placed on its edge and has a cursor", () => {
    const base = allRules.find((r) => r.selector === ".resize-edge");
    expect(base?.decls.get("position")).toBe("fixed");
    for (const cls of CLASSES) {
      const rules = allRules.filter((r) => r.selector.split(",").some((s) => s.trim() === `.resize-edge--${cls}`));
      const has = (p: string) => rules.some((r) => r.decls.has(p));
      expect(has("cursor"), cls).toBe(true);
      if (cls.includes("n")) expect(has("top"), cls).toBe(true);
      if (cls.includes("s")) expect(has("bottom"), cls).toBe(true);
      if (cls.includes("e")) expect(has("right"), cls).toBe(true);
      if (cls.includes("w")) expect(has("left"), cls).toBe(true);
    }
  });

  it("sit above every other layer (z-index)", () => {
    const z = (r: CssRule) => Number.parseInt(r.decls.get("z-index") ?? "", 10);
    const resize = allRules.filter((r) => r.selector.includes(".resize-edge") && !Number.isNaN(z(r)));
    const others = allRules.filter((r) => !r.selector.includes(".resize-edge") && !Number.isNaN(z(r)));
    expect(resize.length).toBeGreaterThan(0);
    const lowestZone = Math.min(...resize.map(z));
    const highest = others.reduce((a, r) => (z(r) > a.z ? { z: z(r), where: `${r.file}: ${r.selector}` } : a), {
      z: -Infinity,
      where: "",
    });
    expect(lowestZone, `resize zones must be above ${highest.where}`).toBeGreaterThan(highest.z);
    // Inline zIndex in components counts too.
    const inline = Object.entries(tsxFiles).flatMap(([f, src]) =>
      [...src.matchAll(/zIndex:\s*(\d+)/g)].map((m) => ({ f, z: Number(m[1]) })),
    );
    for (const { f, z: iz } of inline) expect(iz, f).toBeLessThan(lowestZone);
  });
});

// ── Capabilities ───────────────────────────────────────────────────────────

describe("window capability permissions", () => {
  const cap = JSON.parse(capabilityRaw) as { windows: string[]; permissions: string[] };

  it("apply to the main window", () => {
    expect(cap.windows).toContain("main");
  });

  it("apply to every native-UI popup window (labels native-ui-<printer id>)", () => {
    expect(cap.windows).toContain("native-ui-*");
  });

  it.each([
    "core:window:allow-start-dragging",
    "core:window:allow-start-resize-dragging",
    "core:window:allow-toggle-maximize",
    "core:window:allow-minimize",
    "core:window:allow-close",
  ])("include %s", (perm) => {
    expect(cap.permissions).toContain(perm);
  });
});
