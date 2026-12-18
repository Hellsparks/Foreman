import { describe, expect, it } from "vitest";
import type { SpoolRow } from "../api/types/SpoolRow";
import { baseMaterial, cannotPrint, colourDistance, matchesSpool, searchSpools } from "./spoolSearch";

const row = (id: number, name: string, material: string, color: string, more: Partial<SpoolRow["spool"]> = {}): SpoolRow =>
  ({
    spool: {
      id,
      filament_id: id,
      name,
      vendor: "Bambu",
      material,
      modifier: null,
      abrasive: false,
      color_hex: color,
      multi_color_hexes: [],
      multi_color_direction: null,
      remaining_weight: 500,
      initial_weight: 1000,
      used_weight: 500,
      spool_weight: null,
      location: null,
      lot_nr: null,
      price: null,
      diameter: 1.75,
      density: 1.24,
      extruder_temp: null,
      bed_temp: null,
      first_used: null,
      last_used: null,
      registered: "",
      archived: false,
      comment: null,
      ...more,
    },
    loaded: [],
  }) as SpoolRow;

const brass = { hardened: false, maxNozzleTemp: 300 };
const stock = [
  row(1, "Jade White", "PLA", "FFFFFF"),
  row(2, "Red", "PLA", "C12E1F"),
  row(3, "Carbon", "PETG-CF", "222222", { abrasive: true }),
  row(4, "Orange", "PETG", "FF6A13"),
  row(5, "PEEK natural", "PEEK", "D8C9A6"),
  row(6, "Old red", "PLA", "C00000", { archived: true }),
];

describe("spool search", () => {
  it("materials and colours", () => {
    expect(baseMaterial("PETG-CF")).toBe("PETG");
    expect(baseMaterial("pa6-gf")).toBe("PA");
    expect(colourDistance("ff0000", "#ff0000")).toBe(0);
    expect(colourDistance("ff0000", "c12e1f")).toBeLessThan(colourDistance("ff0000", "ffffff"));
  });
  it("words match id, name, colour, vendor, material", () => {
    expect(matchesSpool(stock[1], "#2")).toBe(true);
    expect(matchesSpool(stock[1], "bambu pla red")).toBe(true);
    expect(matchesSpool(stock[1], "c12e")).toBe(true);
    expect(matchesSpool(stock[1], "petg")).toBe(false);
  });
  it("leaves out what the printer can't print, unless all are shown", () => {
    expect(cannotPrint(stock[2], brass)).toMatch(/abrasive/);
    expect(cannotPrint(stock[4], brass)).toMatch(/360 °C/);
    expect(cannotPrint(stock[2], { hardened: true, maxNozzleTemp: 300 })).toBeNull();
    const ids = searchSpools(stock, "", {}, brass, false).map((h) => h.row.spool.id);
    expect(ids.sort()).toEqual([1, 2, 4]);
    const all = searchSpools(stock, "", {}, brass, true);
    expect(all.map((h) => h.row.spool.id).slice(-2).sort()).toEqual([3, 5]);
    expect(all.at(-1)?.blocked).not.toBeNull();
  });
  it("the file's material first, then the closest colour", () => {
    const ids = searchSpools(stock, "", { material: "PLA", colour: "#FF0000" }, brass, false).map((h) => h.row.spool.id);
    expect(ids).toEqual([2, 1, 4]);
  });
});
