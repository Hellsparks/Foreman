# Calistar and Calitower Z test models

The STL files in `stl/` are third-party work, vendored unmodified.

| | |
|---|---|
| Source | https://github.com/paweller/calistar (folder `stl/`) |
| Commit | `5872aca0620d357345951383973b91027ad23031` (2026-02-17) |
| Licence | GNU GPL version 3, see `LICENSE` in this folder (copied from the same commit) |
| Authors | paweller; Calistar (formerly Fleur de Cali) with history by dirtdigger |
| Checksums | `SHA256SUMS` |

Upstream states: "Calistar source code and stls are distributed under GPL3
license." Foreman is GPL-3.0-or-later. Step-by-step guide:
https://github.com/dirtdigger/fleur_de_cali/wiki

The files here are not edited. At run time Foreman may scale a copy by a
percentage chosen by the user, and stands the Calitower Z models upright
(upstream exports them with the height along Y). Such copies are modified
versions of these models, under the same licence.

To update: copy `stl/` and `LICENSE` from a newer commit, regenerate
`SHA256SUMS`, change the commit above, and add any new file to the catalogue in
`../../src/calistar.rs` (a test fails until the catalogue matches the folder).
