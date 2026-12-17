# CaliStar calibration (XY) — workflow spec

One star print → one set of caliper measurements → results that apply to different places:
- **Skew** is a printer property → applies to the printer.
- **Shrinkage** is a material property → applies to the filament.
- **Extrusion (flow)** is a filament property → suggested, optionally applied to the filament.

## Scope
- **XY Calistar only.** No Z: there is no open-source Z implementation worth bundling
  (Calitower/Califlower Z is paid access). Parked, not planned.
- **No model scaling.** CaliStar ships discrete set sizes; the user picks the one that
  fits the bed. Larger bed → larger star → more measurement points → better signal.
  Files are named `calistar_{width}x{points}.stl`.

## The page (single page)

### Layout (compressed — no wasted width)
- **One toolbar row:** star size · printer · filament picker · "Print star" button, with
  the footprint note as one short muted line at the end. No separate print card.
- **≥1400 px, three columns:** star diagram (up to 520 px, sticky) | readings slot +
  points list (flex, min 360 px) | result rail (320–360 px, sticky). The slot sits beside
  the diagram, so measuring never needs scrolling. Under about 1500 px the sidebar leaves
  less than 520 px for the diagram; it shrinks and the readings keep their 360 px.
- **1100–1400 px:** slot drops under the diagram; rail stays right.
- **<1100 px:** rail drops under everything, not sticky.
- **Number fields are fixed-width** (~110 px, mono, right-aligned) with the diff beside
  them — never stretched to fill a row. In a column under 400 px they narrow and the diff
  drops under them.
- **Caliper error** lives in the Measure header next to Next unmeasured / Diagram / List;
  the usage hint is one muted line.
- **Nothing scrolls horizontally** at any width; long result sub-lines wrap. The SET_SKEW
  command block sits behind "Show commands"; the SAVE_CONFIG checkbox stays visible.
- **Print star** opens its checks (compatibility, plate clear, put the STL in the
  Library) in a row under the toolbar.
- **Acceptance:** at 1920×1080 the diagram, the active point's readings, all result tiles
  and the apply buttons are visible without scrolling. The rail scrolls on its own if an
  open confirm or command block makes it taller than the window.

### Measure interaction (the core UX)
The star diagram is the input surface, not a label on top of a long form.

- **The diagram is pinned/sticky** so the overview stays visible the whole time.
- **Each measurable distance is a real focusable target** on the diagram (x1, x2, y1, y2,
  their inner partners, D and d). Keyboard-reachable buttons with a hover highlight.
- **Click/focus a distance → its readings appear in a fixed slot** (beside the diagram on
  wide screens, beneath it on medium): nominal, up to three caliper fields, live diff. A
  fixed slot, not a floating popover — the star's points cluster in the centre and a
  popover would cover its neighbours.
- **State shows in place on the diagram:** ○ empty, ✓ measured, red when >3% off nominal.
- **Outer/inner are paired**, so a location surfaces both its outer and inner fields
  together — matching how you physically measure them.
- **"Next unmeasured"** jumps to the next empty distance (Enter in a reading also advances).

### Labels and measurement guides on the diagram
- **One label source.** The bundled CaliStar SVG carries its own printed text (x1, y1, D1,
  the Inner/Outer legend) and the arrows belonging to it. Both are stripped at render (the
  files stay unmodified); only the wall geometry is shown and our chips are the only
  labels. Chips sit in empty space next to the face they name, clear of the walls; the
  inner diagonal points have theirs just outside the arm. They scale with the diagram and
  never overlap each other at any star size (tested). Our own small Outer/Inner legend is
  drawn in markup.
- **Dimension lines show exactly where to measure.** For the active point only: a line
  between the exact faces the caliper touches, perpendicular end ticks at each face
  (caliper-jaw style), offset slightly off the wall, nominal mm written on the line.
  Outer = outer colour (blue), inner = inner colour (red), matching the legend. The row
  whose input has focus gets the thicker line; the other stays lighter.
- **Inactive points show no lines** — chip only — so the diagram stays clean.
- **Coordinates are derived, not hand-placed:** each distance's face endpoints (outer
  pair, inner pair) were extracted once from the diagram paths, by casting each of the
  SVG's own arrows onto the wall it points at (`calistarGeometry.ts`). Upstream draws one
  diagram per point count, so sizes with the same count share it. Tested for every bundled
  size: each endpoint lies on a wall edge (±0.5 px at 520 px) and outer span > inner span.

### Result rail
- **X / Y size error and XY skew** tiles, each with its uncertainty and a noise verdict.
- **Extrusion tile (Califlower-style):** per pair, per-face error δ = (outer − inner) / 4
  (positive = over-extrusion, negative = under), combined across pairs with the same
  variance/caliper-error handling as the other results (σ² per pair =
  (σ_outer² + σ_inner² + 2·caliper²) / 16; mean over X and Y pairs). Says over / under
  only when |δ| exceeds that 1σ uncertainty, otherwise "within noise".
  Suggested flow ratio: current × w / (w + 2δ), labelled an estimate. Current flow and
  w = outer wall line width are read from the config embedded in a sliced copy of the star
  in the Library (`Calibration` or `Slicer inbox`); with several copies the page picks the
  newest that has both and lets you choose. Orca/Bambu keys and Prusa's
  `extrusion_multiplier` + external perimeter width are read. If they are missing, show δ
  only and say why.
- **Apply skew → printer.** Klipper: `SET_SKEW` + save via Moonraker. Bambu: no exposed
  skew — show the value, disable apply.
- **Apply shrinkage → filament.** Scale-compensation value stored on the filament and
  written into its `orcaslicer_config`. Stored for the next slice, not a live change to
  the loaded file (written when Foreman didn't slice; it now can, see docs/slicer.md).
- **Apply flow → filament (optional).** Offered only when a suggestion exists (δ outside
  noise). Writes `filament_flow_ratio` into the filament's `orcaslicer_config`, keeping the
  other keys, behind a confirm showing old → new (old = what the filament stores, or "not
  set").

### Fallbacks
- **Phone (doc 06 breakpoint, 760 px):** the diagram becomes a small sticky overview; the
  inputs are one distance at a time with ‹ Prev / Next ›. The filament picker opens as a
  full-screen sheet.
- **List view** toggle on desktop for keyboard-first users. From 1400 px the diagram
  shrinks to a sticky overview beside it; below that it sits above the rows.

## Filament picker (shared component)
Replaces the native dropdown everywhere eventually (calibration first, then New Project
and load-spool). A native `<select>` can't render a colour swatch, so this is a custom
searchable combobox (ARIA listbox pattern), skinned with the `--fw-*` tokens.
- **Closed (trigger):** selected filament's swatch + name + material tag.
- **Open:** type to filter by name / material / vendor; each row is
  `swatch · name · vendor · material · grams left`. A filament with no spool shows
  "no spool" (muted), never "0 g".
- **The swatch is a box, not a dot**: solid for single colour; segments (coaxial) or a
  gradient (longitudinal) for multi-colour, from `multi_color_hexes`.
- Colour is never the only signal — swatch + text.

## Math
Ported from CaliStar's GPL worksheet (GPL3; Foreman is GPL-3.0-or-later). Runs in the page
(`calistarMath.ts`) so results update live. Inputs: caliper outer + paired inner distances
per point. Outputs: dimensional offset (shrinkage), skew, extrusion δ, and an error
estimate from measurement variance that flags when a difference is just noise.

The worksheet's size error cancels flow error only implicitly: outer and inner rows are
averaged together, so it cancels fully when both sides of a point are filled. The
extrusion readout is Foreman's own addition; the ported size and skew maths are unchanged.

## Licensing
Bundle the STL/SVG set from paweller/calistar. Record repo URL + commit, include its
LICENSE, credit the author in Foreman's third-party notices.

## Build status
1. Model catalogue (backend) — PR #38.
2. Page rework + shared FilamentPicker — PR #39 (stacked on #38).
3. Calibration v2: labels, dimension lines, "no spool", extrusion readout
   (`GET /api/calibration/models/{id}/slice-settings`, `POST /api/calibration/flow/{id}`),
   compressed layout — branch calibration-v2, stacked on #39.
