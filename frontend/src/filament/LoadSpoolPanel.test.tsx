// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import LoadSpoolPanel from "./LoadSpoolPanel";

const api = vi.hoisted(() => ({ load: vi.fn(), loaded: vi.fn(), candidates: vi.fn() }));
vi.mock("../api/spools", async (original) => ({
  ...(await original<typeof import("../api/spools")>()),
  spools: api,
}));

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const QUESTION = "Set AMS 1 · slot 1 to PLA #C12E1E?";
const slot = (tool: number) => ({
  printer_id: 4, printer_name: "A1", tool, label: `AMS 1 · slot ${tool + 1}`, spool_id: null, spool: null,
  tray: { slot: tool, material: "PLA", color: "0086D6", remaining: null }, writable: true,
});
const red = {
  spool: { id: 31, name: "Red PLA", material: "PLA", multi_color_hexes: [], color_hex: "C12E1E", remaining_weight: 989 },
  warnings: [], blocked: false, loaded: [],
};

let host: HTMLDivElement;
let root: Root;
beforeEach(async () => {
  api.load.mockReset();
  api.loaded.mockResolvedValue([slot(0), slot(1)]);
  api.candidates.mockResolvedValue([red]);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root.render(<LoadSpoolPanel printerId={4} tool={0} onClose={() => {}} />));
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

const button = (name: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent?.startsWith(name)) as HTMLButtonElement;
const press = async (el: Element) => {
  await act(async () => (el as HTMLElement).click());
};
const card = () => host.querySelector(".load-cand") as HTMLButtonElement;
const refusal = () => Object.assign(new Error(QUESTION), { code: "confirm_write" });

describe("LoadSpoolPanel", () => {
  it("selects nothing until the owner clicks a spool, and forgets the pick on another slot", async () => {
    expect(card().getAttribute("aria-checked")).toBe("false");
    expect(button("Load").disabled).toBe(true);
    await press(card());
    expect(button("Load #31").disabled).toBe(false);
    await press([...host.querySelectorAll(".load-slot")][1]);
    expect(card().getAttribute("aria-checked")).toBe("false");
    expect(button("Load").disabled).toBe(true);
  });

  it("asks before writing a mismatched spool, and cancel loads nothing", async () => {
    api.load.mockRejectedValue(refusal());
    await press(card());
    await press(button("Load #31"));
    expect(host.querySelector('[role="alertdialog"]')?.textContent).toContain(QUESTION);
    await press(button("Cancel"));
    expect(host.querySelector('[role="alertdialog"]')).toBeNull();
    expect(api.load).toHaveBeenCalledTimes(1);
    expect(api.load.mock.calls[0][4]).toBe(false);
  });

  it("sends the confirmation only after the owner says so", async () => {
    api.load.mockRejectedValueOnce(refusal()).mockResolvedValue({ unloaded_from: [] });
    await press(card());
    await press(button("Load #31"));
    await press(button("Write and load"));
    expect(api.load).toHaveBeenCalledTimes(2);
    expect(api.load.mock.calls[1][4]).toBe(true);
  });
});
