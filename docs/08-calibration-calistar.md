# CaliStar calibration (XY) — workflow spec

One star print → one set of caliper measurements → two results that apply to two
different places:
- **Skew** is a printer property → applies to the printer.
- **Shrinkage** is a material property → applies to the filament.

## Scope
- **XY Calistar only.** No Z: there is no open-source Z implementation worth bundling
  (Calitower/Califlower Z is paid access). Parked, not planned.
- **No model scaling.** CaliStar ships discrete set sizes; the user picks the one that
  fits the bed. Larger bed → larger star → more measurement points → better signal.
  Files are named `calistar_{width}x{points}.stl`.

## The page (single page)
Top: star-size dropdown · printer selector · filament picker (see below).
Optional "print the star" action sends the selected model through the existing print
path (no new plumbing, no slicing in Foreman).

### Measure interaction (the core UX)
The star diagram is the input surface, not a label on top of a long form. This removes
the mapping problem (reading a value at "x1 outer" then hunting for its form row).

- **The diagram is pinned/sticky** so the overview stays visible the whole time.
- **Each measurable distance is a real focusable target** on the diagram (x1, x2, y1, y2,
  their inner partners, D and d). Keyboard-reachable buttons, with a hover highlight and a
  one-line hint so it's clearly clickable.
- **Click/focus a distance → its readings appear in a fixed slot directly beneath the
  diagram**: nominal (read-only), the three caliper fields, live diff. A slot beneath —
  not a floating popover — because the star's points cluster in the centre and a popover
  would cover its neighbours. Nothing ever hides the overview.
- **State shows in place on the diagram:** a filled distance gets a check/filled mark; one
  >3% off the nominal glows red right where it is on the part. Progress and problems are
  spatial.
- **Outer/inner are paired** (the inner cancels flow error), so a location surfaces both
  its outer and inner fields together — matching how you physically measure them.
- **"Next unmeasured"** jumps to the next empty distance so you can rip through them.
- **Results + the two apply buttons pin to a sticky right rail**, always visible. This
  also fills the page's empty right side.

Two actions at the bottom of the result rail:
- **Apply skew → printer.** Klipper: `SET_SKEW` + save via Moonraker (immediate). Bambu:
  no exposed skew — show the value, disable apply.
- **Apply shrinkage → filament.** Store a scale-compensation value on the filament and
  write it into the filament's `orcaslicer_config`. "Stored for the next slice," not a
  live change to the loaded file (Foreman doesn't slice).

### Fallbacks
- **Phone (doc 06 breakpoint):** the click-on-diagram + slot won't fit. There the diagram
  stays a small sticky overview and the inputs become a stepped list.
- **Plain list view** is available as a toggle on desktop too, for keyboard-first users or
  anyone who prefers tabbing down a form.

## Filament picker
Replaces the bland native dropdown. A native `<select>` can't render a colour swatch, so
this is a custom searchable combobox (ARIA combobox/listbox pattern), skinned with the
`--fw-*` tokens.
- **Closed (trigger):** selected filament's swatch + name + material tag — e.g.
  `■ Dark Grey · PETG` — not a bare text row.
- **Open:** type to filter by name / material / vendor; each row is
  `swatch · name · material · grams left`.
- **The swatch is a box, not a dot**, so multi-colour filaments render as segments/gradient
  (matches Spoolman's move to a box + `multi_color_hexes`). Solid box for single-colour.
- Reuse the existing Swatches data/concept. Multi-colour needs a `multi_color_hexes` field
  on the filament (Spoolman v0.19.0); single-colour works from the hue/swatch we store.
- Colour is never the only signal — swatch + text, for colourblind users and large
  libraries.

## Math
Ported from CaliStar's GPL worksheet (GPL3; Foreman is GPL-3.0-or-later, so this is
clean). Runs in the page (TS) so results update live. Inputs: caliper outer + paired inner
distances per point. Outputs: dimensional offset (shrinkage), skew, and an error estimate
from measurement variance that flags when a difference is just noise.

## Licensing
Bundle the STL set from paweller/calistar. Record the repo URL + commit, include its
LICENSE, and credit the author in Foreman's third-party notices.

## Build order
1. Model catalogue (backend) — bundle the discrete sizes, list them, send selected to the
   print path. No scaling, no Z. (done / in progress)
2. The page + live math (frontend) — the sticky-diagram input surface above, the filament
   picker, ported TS math.
3. The two applies (backend) — skew→printer (Klipper push), shrinkage→filament
   (field + `orcaslicer_config`).

Design mock of the measure interaction + filament picker goes in the design artifact
first, before Claude Code builds the real page.
