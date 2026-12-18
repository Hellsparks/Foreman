# W25: From a model site to a Project (research, 2026-12-18)

How a model found on MakerWorld or Printables becomes a tracked Project in Foreman: what the
sites give us, what Foreman already does, the workflows, the gaps, and a build order.
Research only: nothing here is built yet beyond what "Today" lists. UI look goes to the
design artifacts; this doc is about the steps. This is the one version: it folds in the
coordinator's parallel draft (project files, `28-models-to-projects.md`): P0 entry points,
the prefilled New Project screen with a fleet check per row, the per-type slice cache (P5),
edge cases and the data sketch.

## 1. Today (what already exists)

| Piece | Where | What it does |
|---|---|---|
| Import | Models tab (doc 24 W4) | Downloads a MakerWorld print profile (one project 3MF) or Printables files into `Library/Models/<Site>/<Model>/`. |
| Provenance | `library_source` (models_web/import.rs) | Each imported file remembers site, model, variant, designer, licence, remote update time. |
| Slice | Models footer "Slice" (#121), Library "Slice" | Opens the Slicer with the file. A multi-plate 3MF keeps its plates and plate names (`plater_name`). |
| Multi-plate | #123 | Slice all plates or one; loose parts that don't fit spill onto extra plates (Orca does it); "Queue all N plates"; "As a project" (one row per plate). |
| Projects | `projects.rs`, ProjectNew | From a template, or from Library files: colour slots grouped by material + colour, spools per slot, sets, due date, "Print all remaining". |
| Templates | TemplateEditor | Saved plates + slots for repeat runs. |

So the parts exist, but they are separate doors: Import, then Slice, then (new) "As a
project". Nothing carries the model's own knowledge (plate names, colours, which part is which)
into the Project, and the Project doesn't know where it came from.

## 2. What the sites give us per model

**MakerWorld print profile** (`ProfileVariant`)
- One project 3MF (not sliced G-code): plates with name, thumbnail, minutes, grams, and filaments
  per plate (material, colour, grams); the printer and nozzle it was made for; other printers it
  fits; needs AMS or not.
- A model often has many profiles (one per printer, a "single colour" and a "multi colour"
  one, a "kit" with every part, a "test print" with one part).
- Download needs a Bambu account token and counts against that account's daily limit.

**Printables model** (`FileVariant`, paused for now)
- A list of files: STL/3MF/STEP, G-code, sometimes in folders ("Body", "Hands"), sometimes with
  counts or colours in the name (`finger_x10.stl`, `eye_white.stl`).
- No plates, no grams, no colours from the API. Print settings exist on the page as text.

**Both**: title, designer, licence, images. That is enough to name and label the Project and
to warn on NC licences (doc 24 W9).

## 3. Workflows

### P1. MakerWorld profile → Project (the main one)
1. Models tab → model → profile row. A new action beside Import/Slice: **Make a project**.
2. Foreman imports the profile (as Import does), then opens the Slicer with it: all plates,
   the printer the fleet-fit verdict named (doc 24 W3), its filaments mapped to loaded spools.
3. The person checks, then presses **Slice**. The result shows the plates.
4. **Next: set up the project** (instead of creating it blind):
   ProjectNew opens prefilled:
   - Name: model title.
   - Rows: one per plate, named by the 3MF plate name ("Head", "Body") with the plate
     thumbnail, time and grams. Plates with no name fall back to "Plate N".
   - Colour slots: grouped by material + colour across plates (the same `groupSlots` rule as
     "from files"), with spools suggested by colour match.
   - Sets (how many complete kits), due date.
   - Source line: "From MakerWorld: <title> by <designer> · CC BY-NC" with the NC warning.
5. **Create** → the Project exists, every row on the fleet queue (or "Create without queueing").

Why prefilled instead of instant: the person still chooses spools, sets and due date, which is
the point of a Project, and it reuses the screen they know.

### P2. Printables kit (many STLs) → Project
1. Model → files list with checkboxes and a **copies** box per file. Foreman suggests counts
   from names (`x10`, `_10x`, `10pcs`) and shows them as suggestions, never silently.
2. **Make a project** → import the ticked files → Slicer with every file as a part, copies set,
   Auto-arrange on.
3. Choose how rows are formed:
   - **Packed** (fewest plates): Orca fills the beds; one row per plate. Fast; a failed plate
     reprints every part on it.
   - **One row per part**: each file sliced on its own (copies on one or more plates); a failed
     part reprints alone. More plates, clearer tracking.
   Default: Packed for small parts, One row per part when any part takes more than half a bed.
4. Colours per part: files named after a colour, or in a colour folder, get a suggested
   filament; the rest use the printer's loaded filament. Then the same ProjectNew prefill as P1.

### P3. Single part, many copies → Project
"I need 40 of this clip": Slice with copies 40 → Orca spills onto as many plates as needed
(verified: 12 → 3 plates) → **As a project** → one row per plate, progress counts parts
(rows carry "×14 parts"). Today this works with the #123 button, without the prefill.

### P4. Repeat orders → Template
On a finished or active Project made from a model: **Save as template**. The template keeps the
source, so when the model changes on the site (doc 24 W8 "Check for update") the template shows
"New version on MakerWorld" with Import new version / Keep. Later Shopify orders (doc 99) start
from the template.

### P5. Mixed fleet (A1 + P1S + Klipper): slice once per printer type, cached
A sliced Bambu 3MF only runs on the printer model it was sliced for; G-code is per printer too.
Today a Project slices once for one printer, so its rows only fit that printer type.

Decision (2026-12-18, merged with the coordinator's draft): **a row is an unsliced plate plus
a cache of sliced files, one per printer type.** The queue picks the cached file that matches
the printer that is free.
- **Cache key**: source file (hash) + plate + machine preset + process preset + filament map
  (which spool/preset feeds which filament). Same key = same file, so 10 copies of a plate on
  three A1s slice once.
- **Filling the cache**: on New Project, "Slice for" lists the printer types in the fleet
  that fit (ticked by default where the fleet check passes); those slice up front. A type that
  wasn't sliced yet is sliced when a printer of that type takes the row (at dispatch), with the
  same key. That's the same cache, filled later; not a separate mode.
- **A slice that fails at dispatch** keeps the row waiting for other printer types and raises
  an Attention item ("Plate 'Head' won't slice for the P1S: <Orca message>").
- **Settings changes** (another process preset, other spools) make a new key; old cached
  files stay until the project ends, then go with it.
- Rows show which types are ready: "A1 ✔ · P1S ✔ · V0 slices when needed".

### P0. Where "Make a project" starts
- **Models**: on a print profile row (MakerWorld) or the file list (Printables), beside Import
  and Slice.
- **Library**: on an imported model folder or a project 3MF / STL selection, beside Slice.
  Same flow from step 2 on (the file is already there, so no download).
- **Slicer result**: "As a project" (#123) becomes "Set up as a project…", which opens the
  same prefilled screen.

### New Project screen, prefilled (draft)
Top to bottom:
1. Name (model title), source line with licence (NC warning), sets, due date.
2. **Rows**: one per plate: thumbnail, plate name, parts on it (×N), time, grams, colours.
3. **Fleet check per row**: which printer types can print it (bed size, nozzle, AMS / tool
   count for the colours, material loaded or in stock). ✔ "A1, P1S", ⚠ "Needs 4 colours:
   only the P1S AMS", ✖ "Too big for every printer". A ✖ row blocks Create until it is
   removed or re-sliced.
4. **Colour slots**: grouped by material + colour across rows; spool suggestions; grams needed
   against grams left ("not enough" in red, as in the Slicer).
5. **Slice for**: printer types (see P5), with an estimate of the slicing time.
6. Create (queue all) / Create paused.

### Edge cases
- A profile made for a printer not in the fleet: the Slicer re-slices for the chosen type;
  the row keeps the profile's plate layout; a plate that no longer fits the bed is split by
  Orca (overflow, #123) and becomes extra rows, named "Head (2)".
- A plate needs more colours than any printer has: ✖ in the fleet check; offer "single colour"
  (map all to one slot) or another profile.
- The same model imported twice (two profiles): rows keep which profile they came from.
- The source model is deleted on the site: the project and its files stay (they are local).
- The download limit is reached mid-way: the project isn't created; "Try again after <time>".
- A spool runs out mid-project: the normal runout/attention path; remaining rows wait.
- An NC licence: warn, never block (doc 24 W9).

### Data sketch
- `project.source_id` → `library_source` (site, model, licence) for the header line.
- `project_plate`: `file_id` (the unsliced source file), `plate` (#123), `copies`,
  `tools_json`.
- New `plate_slice` (cache): `project_plate_id`, `cache_key`, `printer_model` (or machine
  preset), `file_id` (the sliced file), `state` (ready / slicing / failed), `error`,
  `created_at`.
- `queue_item`: keeps `file_id` + `plate`; for a project row the file is chosen from
  `plate_slice` at dispatch by the free printer's type.

### P6. Reprint a failed part
In a Project, a failed row → **Reprint** (already counts remaining). For "One row per part"
rows it reprints just that part; for packed rows it offers "Reprint the whole plate" or "Slice
only the failed parts" (opens the Slicer with those parts).

## 4. Gaps to close

| Gap | Today | Needed |
|---|---|---|
| Row names | "cube · plate 2" | 3MF plate names (already parsed as `plater_name`), thumbnails |
| Prefill | "As a project" creates at once with slots "FILAMENT N" | Open ProjectNew prefilled (name, rows, grouped slots, spool picks, sets, due date) |
| Plates in "from files" | `TemplatePlate.plate` exists (#123); the from-files request has no plate | Add `plate` to `FilePlate`/`SlotMember` so ProjectNew can list plates of one 3MF |
| Source on Project | none | Project keeps the `library_source` it came from; header line + NC warning |
| Copies from names | none | Suggest counts from Printables file names |
| Per-part vs packed | packed only | Choice in P2 |
| Mixed fleet | one printer type | P5: per-type slice cache, picked at dispatch |
| Fleet check per row | none on New Project | P0 screen, item 3 |
| Parts per row | not shown | "×14 parts" on a row (from the slice's copies) |
| Download limit | per import | A kit import = one profile download; tell the person before importing several profiles |

## 5. Build order (suggested)
1. Row names and thumbnails from the 3MF plates; source line on the Project (small, uses
   data we already have).
2. "As a project" opens ProjectNew prefilled (P0 screen, with the fleet check per row); plate
   support in the from-files request.
3. **Make a project** on a MakerWorld profile row and in the Library (P0, P1), chaining
   Import → Slicer → prefill.
4. Save as template with source + update check (P4).
5. Printables kit flow (P2), once Printables is back on.
6. Per-printer-type slice cache, filled up front or at dispatch (P5).

## 6. Questions for the owner
1. Should "Make a project" queue right away, or create the project paused until you press
   Print all? (Suggested: ask on the prefill screen, queue by default.)
2. Packed or one row per part as the Printables default?
3. Mixed fleet: until step 6 lands, is "one printer type per project" fine?
4. For a kit with several MakerWorld profiles (e.g. "body" and "accessories"), one Project with
   both, or one Project per profile?
