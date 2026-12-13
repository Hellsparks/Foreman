// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { draftFromHit, draftToForm, type ExternalHit, type MaterialCatalogue } from "../api/filaments";
import CatalogueHits from "./CatalogueHits";

const api = vi.hoisted(() => ({ external: vi.fn() }));
vi.mock("../api/filaments", async (original) => ({
  ...(await original<typeof import("../api/filaments")>()),
  filamentApi: api,
}));

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const hit: ExternalHit = {
  id: "prusament_petg_jetblack_1000_175_n", vendor: "Prusament", name: "PETG Jet Black", material: "PETG",
  modifiers: ["CF"], colour_kind: "single", colours: ["24292A"], diameter: 1.75, weight: 1000, spool_weight: 186,
  density: 1.27, extruder_temp: 250, bed_temp: null, tag: null, spool_type: "plastic", filament_id: 7, source: "SpoolmanDB",
};
const single = { id: hit.id, name: hit.name, variants: [hit], sources: ["SpoolmanDB", "Open Filament Database"] };
const nfc: ExternalHit = { ...hit, id: "nfc", name: "PETG Jet Black (NFC)", tag: "NFC", weight: 2000, spool_weight: 370, filament_id: null };
const several = { id: hit.id, name: hit.name, variants: [hit, nfc], sources: ["SpoolmanDB"] };
const catalogue: MaterialCatalogue = {
  materials: [{ name: "PETG", nozzle_temp: 240, bed_temp: 80, density: 1.27, hint: "" }],
  modifier_groups: [{ label: "Fill", items: [{ name: "CF", abrasive: true, why: "carbon fibre" }] }],
} as unknown as MaterialCatalogue;

describe("draftFromHit", () => {
  it("fills the form and keeps the catalogue's id and weights", () => {
    const d = draftFromHit(hit, catalogue);
    expect(d).toMatchObject({ vendor: "Prusament", name: "PETG Jet Black", material: "PETG", colours: ["#24292a"] });
    expect(d).toMatchObject({ diameter: "1.75", nozzle: "250", bed: "80", abrasive: true });
    const form = draftToForm(d, []);
    expect(form).toMatchObject({ external_id: hit.id, weight: 1000, spool_weight: 186, vendor_name: "Prusament" });
  });
  it("sends no catalogue fields for a form filled by hand", () => {
    const form = draftToForm({ ...draftFromHit(hit, null), external: undefined }, []);
    expect(form).toMatchObject({ external_id: null, weight: null, spool_weight: null });
  });
});

describe("CatalogueHits", () => {
  let host: HTMLDivElement;
  let root: Root;
  const picked = vi.fn();
  const show = async (query: string) => {
    await act(async () => root.render(<CatalogueHits query={query} onPick={picked} />));
    await act(async () => void vi.advanceTimersByTime(200));
  };
  beforeEach(() => {
    vi.useFakeTimers();
    api.external.mockReset();
    api.external.mockResolvedValue({ sources: ["SpoolmanDB", "Open Filament Database"], total: 2, items: [single] });
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    document.body.innerHTML = "";
    vi.useRealTimers();
  });

  it("waits for two letters, then lists matches and marks what you own", async () => {
    await show("p");
    expect(api.external).not.toHaveBeenCalled();
    await show("prusament");
    expect(api.external).toHaveBeenCalledWith("prusament");
    const row = host.querySelector(".cat-opt") as HTMLButtonElement;
    expect(row.textContent).toContain("Prusament PETG Jet Black");
    expect(row.textContent).toContain("PETG CF · 1.75 mm · 1 kg");
    expect(row.textContent).toContain("owned");
    await act(async () => row.click());
    expect(picked).toHaveBeenCalledWith(hit);
  });

  it("loads the next page on request", async () => {
    await show("prusament");
    api.external.mockResolvedValue({ sources: ["SpoolmanDB", "Open Filament Database"], total: 2, items: [{ ...single, id: "second" }] });
    await act(async () => (host.querySelector(".cat-more") as HTMLButtonElement).click());
    expect(api.external).toHaveBeenLastCalledWith("prusament", 1);
    expect(host.querySelectorAll(".cat-opt")).toHaveLength(2);
    expect(host.querySelector(".cat-more")).toBeNull();
  });

  it("shows one row for several variants and picks the one chosen", async () => {
    picked.mockReset();
    api.external.mockResolvedValue({ sources: ["SpoolmanDB", "Open Filament Database"], total: 1, items: [several] });
    await show("prusament");
    const row = host.querySelector(".cat-opt") as HTMLButtonElement;
    expect(row.textContent).toContain("2 variants");
    expect(row.textContent).toContain("1 kg / 2 kg");
    expect(row.textContent).toContain("owned");
    expect(row.getAttribute("aria-expanded")).toBe("false");
    await act(async () => row.click());
    expect(picked).not.toHaveBeenCalled();
    const options = [...host.querySelectorAll<HTMLButtonElement>(".cat-variant")];
    expect(options.map((o) => o.textContent)).toEqual([
      "No tag · 1 kg · empty spool 186 gowned",
      "NFC · 2 kg · empty spool 370 g",
    ]);
    await act(async () => options[1].click());
    expect(picked).toHaveBeenCalledWith(nfc);
  });
});
