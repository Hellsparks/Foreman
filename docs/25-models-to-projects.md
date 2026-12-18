# W25: From a model site to a Project (research, 2026-12-18)

How a model found on MakerWorld or Printables becomes a tracked Project in Foreman: what the
sites give us, what Foreman already does, the workflows, the gaps, and a build order.
Research only: nothing here is built yet beyond what "Today" lists. UI look goes to the
design artifacts; this doc is about the steps.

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

### P5. Mixed fleet (A1 + P1S + Klipper)
A sliced Bambu 3MF only runs on the printer model it was sliced for; G-code is per printer too.
A Project slices once for one printer, so its rows only fit that printer type.
Options:
- **a) One printer type per project** (today): simple; the other printers sit idle for it.
- **b) Slice per printer type**: "Slice for A1 and P1S" makes one file per type for every row;
  the scheduler picks the file matching the free printer. Uses the whole fleet; more slicing and
  disk; rows need "files per printer type".
- **c) Slice late**: rows keep the unsliced plate; Foreman slices when a printer takes it. Best
  fleet use, but a slice failure shows up at print time and settings can drift between copies.
Recommended: a) now, b) as the next step. c) stays out.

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
| Mixed fleet | one printer type | P5 b) |
| Parts per row | not shown | "×14 parts" on a row (from the slice's copies) |
| Download limit | per import | A kit import = one profile download; tell the person before importing several profiles |

## 5. Build order (suggested)
1. Row names and thumbnails from the 3MF plates; source line on the Project (small, uses
   data we already have).
2. "As a project" opens ProjectNew prefilled; plate support in the from-files request.
3. **Make a project** on a MakerWorld profile row (P1), chaining Import → Slicer → prefill.
4. Save as template with source + update check (P4).
5. Printables kit flow (P2), once Printables is back on.
6. Per-printer-type slices (P5 b).

## 6. Questions for the owner
1. Should "Make a project" queue right away, or create the project paused until you press
   Print all? (Suggested: ask on the prefill screen, queue by default.)
2. Packed or one row per part as the Printables default?
3. Mixed fleet: is "one printer type per project" fine for now?
4. For a kit with several MakerWorld profiles (e.g. "body" and "accessories"), one Project with
   both, or one Project per profile?
