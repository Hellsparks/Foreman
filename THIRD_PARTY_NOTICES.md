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

Rust and npm dependencies carry their own licences in their packages.
