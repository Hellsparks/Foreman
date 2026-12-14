/** Sections of the pages that have them: the pages' own tabs and the phone bottom bar's sheets. */
export const JOBS_TABS = [
  ["queue", "Queue"],
  ["history", "History"],
  ["stats", "Stats"],
] as const;

export const FILAMENT_TABS = [
  ["spools", "Spools"],
  ["filaments", "Filaments"],
  ["inventory", "Inventory"],
  ["vendors", "Vendors"],
  ["locations", "Locations"],
] as const;

export const TOOLS_TABS = [
  ["cal", "Calistar"],
  ["resonance", "Resonance"],
  ["swatch", "Swatches"],
  ["import", "Import"],
  ["export", "Export"],
] as const;

/** Tools tabs that need filament records; gone while tracking is Off. */
export const TOOLS_RECORD_TABS: readonly string[] = ["swatch"];
