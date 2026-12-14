# Third-party notices

Foreman is GPL-3.0-or-later. It bundles the following third-party works.

## Calistar (XY calibration test models)

- **What:** the STL files `calistar_{width}x{points}.stl`, compiled into the server
  binary and offered in Tools → Calibration.
- **Author:** paweller (https://github.com/paweller); Calistar was formerly Fleur de Cali
  by dirtdigger (https://github.com/dirtdigger/fleur_de_cali).
- **Source:** https://github.com/paweller/calistar, commit
  `5872aca0620d357345951383973b91027ad23031`, folder `stl/calistar/`.
- **Licence:** GNU GPL v3 —
  [`crates/foreman-core/assets/calistar/LICENSE`](crates/foreman-core/assets/calistar/LICENSE).
- **Also from the same commit:** the measuring diagrams `worksheet/docs/img/meas_pts_{2..5}.svg`
  (served from `frontend/public/calistar/`, unmodified) and the worksheet maths in
  `worksheet/docs/javascript/calibration.js`, ported to TypeScript in
  `frontend/src/calibration/calistarMath.ts`.
- **Provenance and checksums:**
  [`crates/foreman-core/assets/calistar/NOTICE.md`](crates/foreman-core/assets/calistar/NOTICE.md).

## Prusa error codes (Buddy firmware)

- **What:** `buddy-error-codes.yaml`, compiled into the server binary. It gives the
  title and text of a dialog that a Prusa printer sends as a code only (e.g. `13805`,
  "A filament specified in the G-code is either not loaded or wrong type."), shown in
  its Attention item and the printer's Live tab with a link to Prusa's help page.
- **Author:** Prusa Research a.s.
- **Source:** https://github.com/prusa3d/Prusa-Error-Codes, commit
  `27d6a279d14cc590e70f054b14db2781250b2d7e`, file `yaml/buddy-error-codes.yaml`
  (unmodified).
- **Licence:** GNU GPL v3 —
  [`crates/foreman-core/assets/prusa-error-codes/LICENSE`](crates/foreman-core/assets/prusa-error-codes/LICENSE).
- **Provenance and checksums:**
  [`crates/foreman-core/assets/prusa-error-codes/NOTICE.md`](crates/foreman-core/assets/prusa-error-codes/NOTICE.md).

## SpoolmanDB (filament catalogue snapshot)

- **What:** `filaments.json` (gzipped) and `materials.json`, compiled into the server
  binary as the offline copy behind "Start from catalogue" and `/api/v1/external/*`.
  A newer copy is downloaded at run time.
- **Author:** Donkie and contributors.
- **Source:** https://github.com/Donkie/SpoolmanDB, as published at
  https://donkie.github.io/SpoolmanDB/ on 2026-12-13.
- **Licence:** MIT —
  [`crates/spoolman-rs/data/spoolmandb/LICENSE`](crates/spoolman-rs/data/spoolmandb/LICENSE).

## Open Filament Database (filament catalogue snapshot)

- **What:** `json/all.json` converted to Foreman's catalogue entries (gzipped), compiled into
  the server binary as the offline copy. A newer copy is downloaded at run time.
- **Author:** SimplyPrint ApS and the Open Filament Database contributors.
- **Source:** https://openfilamentdatabase.org
  (https://github.com/OpenFilamentCollective/open-filament-database), version 2026.12.11.
- **Licence:** MIT —
  [`crates/foreman-server/data/ofd/LICENSE`](crates/foreman-server/data/ofd/LICENSE).

## Klippain Shake&Tune and Klipper (resonance maths)

- **What:** no files are bundled. `crates/foreman-core/src/shaketune.rs` is a Rust port
  of the power spectral density, peak, damping, belt similarity and health maths;
  `crates/foreman-core/src/shaper.rs` is a Rust port of the input shaper definitions,
  their fit and Shake&Tune's recommendation.
- **Authors:** Félix Boisselier (Frix_x) and contributors; Kevin O'Connor, Dmitry Butyugin
  and the Klipper contributors.
- **Source:** https://github.com/Frix-x/klippain-shaketune v6.0.0 (commit `354ee4b`):
  `shaketune/helpers/common_func.py`, `shaketune/graph_creators/computations/belts_computation.py`,
  `shaketune/graph_creators/computations/shaper_computation.py`;
  https://github.com/Klipper3d/klipper `klippy/extras/shaper_calibrate.py`,
  `klippy/extras/shaper_defs.py`.
- **Licence:** GNU GPL v3, as Foreman.

Rust and npm dependencies carry their own licences in their packages.
