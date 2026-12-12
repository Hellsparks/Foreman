// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import PrinterSpoolsTab from "./PrinterSpoolsTab";
import { amsDrift, finderList, needsConfirm } from "./spoolFinder";

const api = vi.hoisted(() => ({
  slots: vi.fn(), candidates: vi.fn(), list: vi.fn(), load: vi.fn(), undo: vi.fn(), unload: vi.fn(), reweigh: vi.fn(),
}));
vi.mock("../api/spools", async (original) => ({
  ...(await original<typeof import("../api/spools")>()),
  spools: api,
}));
vi.mock("../hooks/useEventStream", () => ({ useEventStream: () => {} }));

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const slot = (tool: number, color = "0086D6", printer_write = "now") => ({
  printer_id: 4, printer_name: "A1", tool, label: `AMS 1 · slot ${tool + 1}`, spool_id: null, spool: null,
  tray: { slot: tool, material: "PLA", color, remaining: null }, writable: true, printer_write,
});
const offer = (id: number, material: string, color_hex: string, extra: object = {}) => ({
  spool: { id, name: `${material} ${id}`, vendor: "Acme", material, modifier: null, location: "Shelf", color_hex,
    multi_color_hexes: [], remaining_weight: 800, initial_weight: 1000 },
  warnings: [], blocked: false, loaded: [], ...extra,
});
const blue = offer(1, "PLA", "0086D6");
const red = offer(2, "PLA", "C12E1E");
const petg = offer(3, "PETG", "0086D6");

const filters = { q: "", notLoaded: false, low: false, showAll: false };
const ids = (l: { shown: { spool: { id: number } }[] }) => l.shown.map((o) => o.spool.id);

describe("the finder", () => {
  const target = { material: "PLA", colour: "0086D6" };

  it("shows the slot's material, nearest colour first, and counts the rest", () => {
    const all = [red, petg, blue] as never[];
    expect(ids(finderList(all, target, filters))).toEqual([1, 2]);
    expect(finderList(all, target, filters).hidden).toBe(1);
    expect(ids(finderList(all, target, { ...filters, showAll: true }))).toEqual([1, 2, 3]);
  });

  it("hides what the printer can't take until asked", () => {
    const all = [blue, offer(6, "PLA", "0086D6", { blocked: true })] as never[];
    expect(ids(finderList(all, target, filters))).toEqual([1]);
    expect(ids(finderList(all, target, { ...filters, showAll: true }))).toEqual([1, 6]);
  });

  it("searches and filters by the chips", () => {
    const loaded = offer(4, "PLA", "000000", { loaded: [{ printer_id: 4, tool: 1, label: "s", printer_name: "A1" }] });
    const low = offer(5, "PLA", "FFFFFF");
    low.spool.remaining_weight = 40;
    const all = [blue, red, loaded, low] as never[];
    expect(ids(finderList(all, target, { ...filters, q: "#2" }))).toEqual([2]);
    expect(ids(finderList(all, target, { ...filters, q: "red" }))).toEqual([2]);
    expect(ids(finderList(all, target, { ...filters, notLoaded: true }))).not.toContain(4);
    expect(ids(finderList(all, target, { ...filters, low: true }))).toEqual([5]);
  });

  it("asks only for a mismatch with the tray or a move", () => {
    const s = slot(0) as never;
    expect(needsConfirm(s, blue as never)).toBe(false);
    expect(needsConfirm(s, red as never)).toBe(true);
    expect(needsConfirm(s, petg as never)).toBe(true);
    const moved = offer(1, "PLA", "0086D6", { loaded: [{ printer_id: 4, tool: 2, label: "s", printer_name: "A1" }] });
    expect(needsConfirm(s, moved as never)).toBe(true);
  });

  it("notices an RFID reading that has drifted", () => {
    const s = { ...slot(0), tray: { ...slot(0).tray, remaining: 50 }, spool: blue.spool };
    expect(amsDrift(s as never)).toEqual({ percent: 50, grams: 500 });
    s.tray.remaining = 80;
    expect(amsDrift(s as never)).toBeNull();
  });
});

let host: HTMLDivElement;
let root: Root;
const text = () => host.textContent ?? "";
const click = async (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const button = (label: string | RegExp) =>
  [...host.querySelectorAll("button")].find((b) =>
    typeof label === "string" ? b.textContent === label : label.test(b.textContent ?? ""),
  )!;
const slotCard = (tool: number) => host.querySelector(`[data-tool="${tool}"]`)!;

async function fire(el: Element, type: string, data: Map<string, string>) {
  const e = new Event(type, { bubbles: true, cancelable: true });
  Object.assign(e, { dataTransfer: { setData: (k: string, v: string) => data.set(k, v), getData: (k: string) => data.get(k) ?? "" } });
  await act(async () => void el.dispatchEvent(e));
}

describe("the Spools tab", () => {
  beforeEach(async () => {
    Object.values(api).forEach((f) => f.mockReset());
    api.slots.mockResolvedValue([slot(0), slot(1, "C12E1E")]);
    api.candidates.mockResolvedValue([blue, red, petg]);
    api.list.mockResolvedValue([blue, red, petg]);
    api.load.mockResolvedValue({ printer_write: "written", unloaded_from: [] });
    api.undo.mockResolvedValue({ printer_write: "written" });
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    await act(async () =>
      root.render(
        <MemoryRouter>
          <PrinterSpoolsTab printerId={4} />
        </MemoryRouter>,
      ),
    );
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("assigns a matching spool on one click and can undo it", async () => {
    await click(slotCard(0).querySelector("button")!);
    await click(button(/#1 PLA 1/));
    expect(api.load).toHaveBeenCalledWith(4, 0, 1, undefined, false);
    expect(text()).toContain("Assigned #1 PLA 1 to AMS 1 · slot 1. Set on the printer.");
    await click(button("Undo"));
    expect(api.undo).toHaveBeenCalledWith(4, 0);
  });

  it("asks before a mismatch, and Cancel changes nothing", async () => {
    await click(slotCard(0).querySelector("button")!);
    await click(button(/#2 PLA 2/));
    expect(text()).toContain("Assign #2 PLA 2 to AMS 1 · slot 1?");
    expect(text()).toContain("Printer says now");
    await click(button("Cancel"));
    expect(api.load).not.toHaveBeenCalled();
    await click(button(/#2 PLA 2/));
    await click(button("Assign"));
    expect(api.load).toHaveBeenCalledWith(4, 0, 2, undefined, true);
  });

  it("marks a spool Foreman put there itself, and one tap confirms it", async () => {
    api.slots.mockResolvedValue([{ ...slot(0), spool_id: 1, spool: blue.spool, assumed: true }]);
    await act(async () => root.unmount());
    root = createRoot(host);
    await act(async () => root.render(<MemoryRouter><PrinterSpoolsTab printerId={4} /></MemoryRouter>));
    expect(text()).toContain("Assumed");
    await click(button("That's it"));
    expect(api.load).toHaveBeenCalledWith(4, 0, 1);
  });

  it("says the printer is left alone for an RFID slot", async () => {
    api.slots.mockResolvedValue([slot(0, "0086D6", "rfid")]);
    await act(async () => root.unmount());
    root = createRoot(host);
    await act(async () => root.render(<MemoryRouter><PrinterSpoolsTab printerId={4} /></MemoryRouter>));
    await click(button(/#2 PLA 2/));
    expect(text()).toContain("Printer unchanged (RFID)");
  });

  it("assigns by dragging onto a slot, marked for match or mismatch", async () => {
    const data = new Map<string, string>();
    await fire(button(/#2 PLA 2/), "dragstart", data);
    expect(slotCard(1).className).toContain("pslot--drop-ok");
    expect(slotCard(0).className).toContain("pslot--drop-warn");
    await fire(slotCard(1), "drop", data);
    expect(api.load).toHaveBeenCalledWith(4, 1, 2, undefined, false);
  });
});
