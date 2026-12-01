# Calistar test models (XY)

The STL files in `stl/calistar/` are third-party work, vendored unmodified.

| | |
|---|---|
| Source | https://github.com/paweller/calistar (folder `stl/calistar/`) |
| Commit | `5872aca0620d357345951383973b91027ad23031` (2026-02-17) |
| Licence | GNU GPL version 3, see `LICENSE` in this folder (copied from the same commit) |
| Authors | paweller; Calistar (formerly Fleur de Cali) by dirtdigger |
| Checksums | `SHA256SUMS` |

Upstream states: "Calistar source code and stls are distributed under GPL3
license." Foreman is GPL-3.0-or-later. Step-by-step guide:
https://github.com/dirtdigger/fleur_de_cali/wiki

Only the XY Calistar sizes are bundled; upstream's Calitower Z files are not
(docs/08-calibration-calistar.md: no Z). Files are named
`calistar_{width}x{points}.stl`; Foreman reads width and measure-point count
from the name.

To update: copy `stl/calistar/` and `LICENSE` from a newer commit, regenerate
`SHA256SUMS`, change the commit above, and add any new file to `ASSETS` in
`../../src/calistar.rs` (a test fails until the list matches the folder).
