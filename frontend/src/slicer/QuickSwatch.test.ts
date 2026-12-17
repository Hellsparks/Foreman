import { describe, expect, it } from "vitest";
import type { LoadedSlot } from "../api/types/LoadedSlot";
import { swatchSlot } from "./QuickSwatch";

const slot = (printer_id: number, tool: number, filament_id: number | null): LoadedSlot =>
  ({
    printer_id,
    printer_name: `P${printer_id}`,
    tool,
    label: `T${tool}`,
    spool_id: filament_id == null ? null : 100 + tool,
    spool: filament_id == null ? null : { id: 100 + tool, filament_id },
  }) as unknown as LoadedSlot;

describe("swatchSlot", () => {
  it("picks a printer set up for slicing that has this filament loaded", () => {
    const loaded = [slot(1, 0, 7), slot(2, 3, 7), slot(2, 1, 9)];
    expect(swatchSlot(7, loaded, new Set([2]))?.printer_id).toBe(2);
    expect(swatchSlot(7, loaded, new Set([2]))?.tool).toBe(3);
    expect(swatchSlot(7, loaded, new Set([1, 2]))?.printer_id).toBe(1);
  });
  it("finds none when nothing set up has it loaded (Tools → Swatches asks)", () => {
    expect(swatchSlot(7, [slot(1, 0, 7)], new Set([2]))).toBeNull();
    expect(swatchSlot(8, [slot(1, 0, 7), slot(1, 1, null)], new Set([1]))).toBeNull();
  });
});
