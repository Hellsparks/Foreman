/** Pure helpers for Tools → Swatches / Export (unit-tested). */
import type { ExportRow } from "../api/types/ExportRow";

/** Filament matches a search: vendor, name, material, id. */
export function matches(r: ExportRow, q: string): boolean {
  const s = q.trim().toLowerCase();
  if (!s) return true;
  return [r.vendor ?? "", r.name, r.material ?? "", `#${r.id}`].join(" ").toLowerCase().includes(s);
}

export function label(r: ExportRow): string {
  return [r.vendor, r.material, r.name].filter(Boolean).join(" ");
}

/** What the Export tab's cards say. */
export function exportSummary(rows: ExportRow[], selected: Set<number>) {
  const scope = selected.size > 0 ? rows.filter((r) => selected.has(r.id)) : rows;
  const multiOrca = scope.filter((r) => r.orca.multi_colour).length;
  const withShrink = scope.filter((r) => r.orca.shrinkage_xy != null || r.orca.shrinkage_z != null).length;
  const hue = scope.filter((r) => r.hueforge_skip === null).length;
  const hueMulti = scope.filter((r) => r.hueforge_skip === "multi_colour").length;
  const missingTd = rows.filter((r) => r.hueforge_skip === "missing_td");
  return { scope: scope.length, multiOrca, withShrink, hue, hueMulti, missingTd };
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}
