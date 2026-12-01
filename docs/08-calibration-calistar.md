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
Top row: star-size dropdown · printer selector · filament selector.

Flow:
1. Pick size, printer, filament.
2. Send the selected star to the printer through the existing print path (no new
   plumbing, no slicing in Foreman).
3. Measure panel populates to the size's measurement-point count. Three fields per
   measurement. Skew, shrinkage and the error estimate recompute **live** as values are
   entered.
4. Two actions at the bottom:
   - **Apply skew → printer.** Klipper: `SET_SKEW` + save via Moonraker (takes effect
     immediately). Bambu: no exposed skew — show the value, disable apply.
   - **Apply shrinkage → filament.** Store a scale-compensation value on the filament and
     write it into the filament's `orcaslicer_config`. This is "stored for the next
     slice," not a live change to the loaded file (Foreman doesn't slice).

## Math
Ported from CaliStar's GPL worksheet (GPL3; Foreman is GPL-3.0-or-later, so this is
clean). Runs in the page (TS) so the results update live. Inputs: caliper outer + paired
inner distances per point. Outputs: dimensional offset (shrinkage), skew, and an error
estimate from measurement variance that flags when a difference is just noise.

## Licensing
Bundle the STL set from paweller/calistar. Record the repo URL + commit, include its
LICENSE, and credit the author in Foreman's third-party notices.

## Build order
Status 2026-11-30: 1–3 built on branch `calistar-models` (applies reuse the session 32 endpoints).

1. Model catalogue (backend) — bundle the discrete sizes, list them, send selected to the
   print path. No scaling, no Z.
2. The page + live math (frontend) — ported TS math, the single page above.
3. The two applies (backend) — skew→printer (Klipper push), shrinkage→filament
   (field + `orcaslicer_config`).
