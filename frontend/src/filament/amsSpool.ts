/** A Bambu spool the AMS read, as a new filament + spool (doc 11 "identity"). */
import type { AmsQuestion } from "../api/ams";
import { emptyDraft, type FilamentDraft, type FilamentRow, type MaterialCatalogue } from "../api/filaments";
import { colourName } from "./spoolFinder";

const FILLED = ["CF", "GF"];

export function bambuSpool(q: AmsQuestion, catalogue: MaterialCatalogue): { draft: FilamentDraft; weight: number } {
  // "PLA-CF" is PLA with the CF modifier.
  const parts = (q.tray?.material ?? "PLA").split("-");
  const mods = parts.filter((p, i) => i > 0 && FILLED.includes(p));
  const base = mods.length ? parts.filter((p) => !mods.includes(p)).join("-") : parts.join("-");
  const mat = catalogue.materials.find((m) => m.name.toLowerCase() === base.toLowerCase());
  const empty = emptyDraft(mat ?? catalogue.materials[0]);
  const colour = q.tray?.color;
  return {
    draft: {
      ...empty,
      // Only a tag says it is Bambu's own; otherwise the tray just holds what was typed in.
      vendor: q.identity.tray_uuid ? "Bambu Lab" : "",
      name:
        q.identity.name ??
        ([q.tray?.material, colour ? colourName(colour) : ""].filter(Boolean).join(" ") || "New filament"),
      material: mat?.name ?? base,
      mods,
      abrasive: mods.length > 0,
      colours: colour ? [`#${colour.toLowerCase()}`] : empty.colours,
    },
    weight: q.identity.weight_g ?? 1000,
  };
}

/** A filament already on record that the draft would duplicate. */
export function sameFilament(f: FilamentRow, d: FilamentDraft): boolean {
  return (
    (f.vendor ?? "").toLowerCase().startsWith("bambu") &&
    f.name.toLowerCase() === d.name.toLowerCase() &&
    f.material === d.material &&
    f.colours.some((c) => `#${c.toLowerCase()}` === d.colours[0])
  );
}
