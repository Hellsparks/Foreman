// @vitest-environment jsdom
/** The bottom bar's sheets: a tap goes there, swipe up or long-press lists its pages. */
import { act, useMemo, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../hooks/useMediaQuery", () => ({
  usePhone: () => true,
  useMediaQuery: () => true,
  OVERLAY_INSPECTOR_QUERY: "(max-width: 1199px)",
  PHONE_QUERY: "(max-width: 759px)",
}));
vi.mock("../filament/policy", () => ({ useFilament: () => ({ spools: true, filamentRecords: true }) }));
vi.mock("../send/SendProvider", () => ({ useSend: () => ({ openSend: () => {} }) }));
vi.mock("../pages/Settings", () => ({ SETTINGS_SECTIONS: [{ id: "appearance", label: "Appearance" }] }));

import EdgePanel from "../ui/EdgePanel";
import PhoneNav, { type SheetKey } from "./PhoneNav";
import { NavSlotContext } from "./navSlot";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let where = "";
function Harness() {
  const { pathname, search } = useLocation();
  where = pathname + search;
  const [sheet, setSheet] = useState<{ key: SheetKey; open: boolean }>({ key: "more", open: false });
  const [slot, setSlot] = useState<HTMLDivElement | null>(null);
  const value = useMemo(() => ({ slot, close: () => setSheet((s) => ({ ...s, open: false })) }), [slot]);
  return (
    <NavSlotContext.Provider value={value}>
      {pathname === "/jobs" && (
        <EdgePanel side="left" label="Jobs sections">
          <div role="tablist">
            <button type="button" role="tab" aria-selected="true">
              Queue
            </button>
          </div>
        </EdgePanel>
      )}
      <PhoneNav sheet={sheet} onSheet={setSheet} slotRef={setSlot} />
    </NavSlotContext.Provider>
  );
}

let host: HTMLDivElement;
let root: Root;
function mount(at: string) {
  act(() =>
    root.render(
      <MemoryRouter initialEntries={[at]}>
        <Harness />
      </MemoryRouter>,
    ),
  );
}
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.getElementById("fw-overlay-root")?.remove();
  vi.useRealTimers();
});

const button = (label: string) => [...host.querySelectorAll<HTMLElement>(".phone-nav__btn")].find((b) => b.textContent === label)!;
const sheet = () => document.querySelector<HTMLElement>(".phone-sheet--nav")!;
const entries = () => [...sheet().querySelectorAll<HTMLElement>('a, [role="tab"]')].map((a) => a.textContent);
const click = (el: Element) => act(() => void el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true })));
const pointer = (el: Element, type: string, x: number, y: number) =>
  act(() => void el.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 })));

async function swipeUp(el: Element) {
  pointer(el, "pointerdown", 40, 800);
  pointer(el, "pointermove", 42, 760);
  pointer(el, "pointerup", 42, 760);
  // A person cannot tap again within the time the release click is held back.
  await act(() => new Promise((r) => setTimeout(r, 150)));
}

describe("bottom bar sheets", () => {
  it("a tap navigates and opens nothing", () => {
    mount("/fleet");
    click(button("Jobs"));
    expect(where).toBe("/jobs");
    expect(sheet().dataset.open).toBe("false");
  });

  it("swipe up lists a section's pages without leaving, and an entry navigates and closes", async () => {
    mount("/fleet");
    await swipeUp(button("Jobs"));
    click(button("Jobs")); // the click a browser may send after the gesture
    expect(where).toBe("/fleet");
    expect(sheet().dataset.open).toBe("true");
    expect(entries()).toEqual(["Queue", "History", "Stats"]);
    click(sheet().querySelectorAll("a")[1]);
    expect(where).toContain("/jobs");
    expect(sheet().dataset.open).toBe("false");
  });

  it("swipe up on Start print offers Models, which navigates", async () => {
    mount("/fleet");
    await swipeUp(button("Start print"));
    click(button("Start print")); // the click a browser may send after the gesture
    expect(sheet().dataset.open).toBe("true");
    expect(sheet().getAttribute("aria-label")).toBe("Start print");
    expect(sheet().textContent).toContain("Send a file…");
    expect(entries()).toEqual(["Models"]);
    click(sheet().querySelector("a")!);
    expect(where).toBe("/models");
    expect(sheet().dataset.open).toBe("false");
  });

  it("long press opens the same sheet", () => {
    vi.useFakeTimers();
    mount("/fleet");
    pointer(button("Filament"), "pointerdown", 40, 800);
    act(() => void vi.advanceTimersByTime(600));
    expect(sheet().dataset.open).toBe("true");
    expect(entries()).toEqual(["Spools", "Filaments", "Inventory", "Vendors", "Locations"]);
  });

  it("on the page itself shows its own switcher, which closes the sheet", async () => {
    mount("/jobs");
    expect(document.querySelector(".edge-tab")).toBeNull();
    await swipeUp(button("Jobs"));
    expect(entries()).toEqual(["Queue"]);
    click(sheet().querySelector('[role="tab"]')!);
    expect(sheet().dataset.open).toBe("false");
  });

  it("More lists the other sections and their pages; the backdrop closes it", () => {
    mount("/settings/appearance");
    click(button("More"));
    expect(entries()).toEqual(["Library", "Projects", "Service", "Tools", "Calistar", "Resonance", "Swatches", "Import", "Export", "Settings", "Appearance"]);
    expect([...sheet().querySelectorAll('[aria-current="page"]')].map((a) => a.textContent)).toEqual(["Settings", "Appearance"]);
    click(document.querySelector(".phone-sheet__scrim")!);
    expect(sheet().dataset.open).toBe("false");
  });
});
