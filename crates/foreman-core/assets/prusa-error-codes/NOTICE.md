# Prusa error codes (Buddy firmware)

`buddy-error-codes.yaml` is third-party data, vendored unmodified and compiled into
the binary (`include_str!` in `../../src/prusa_errors.rs`). Foreman uses it to show
the title and text of a dialog that a Prusa printer sends as a code only (for
example `13805`, "A filament specified in the G-code is either not loaded or wrong
type."), with a link to `https://help.prusa3d.com/en/<code>`.

| | |
|---|---|
| Source | https://github.com/prusa3d/Prusa-Error-Codes (file `yaml/buddy-error-codes.yaml`) |
| Commit | `27d6a279d14cc590e70f054b14db2781250b2d7e` (2026-12-02) |
| Git blob | `0dc69a99e48ba1a82bc9222c09311f9bc91484c3` (same as upstream at that commit) |
| Licence | GNU GPL version 3, see `LICENSE` in this folder (copied from the same commit) |
| Author | Prusa Research a.s. |
| Checksums | `SHA256SUMS` |

Upstream's licence names GPL version 3 without a version restriction; Foreman is
GPL-3.0-or-later, so the combined work is distributed under GPL-3.0.

Codes are `XXYZZ`: `XX` is the printer (the decimal of upstream's
`prusaerrors/shared/codes.py` `Printer` ids, e.g. 13 = MK4), `Y` the category
(8 = dialogs for Connect), `ZZ` the error. The YAML stores `XX` literally and lists
the firmware flavours each entry applies to; `PRINTER_FLAVOURS` in
`prusa_errors.rs` maps the prefix to a flavour.

To update: copy `yaml/buddy-error-codes.yaml` and `LICENSE` from a newer commit,
regenerate `SHA256SUMS` (`sha256sum buddy-error-codes.yaml LICENSE`), change the
commit and blob above, and check `PRINTER_FLAVOURS` against `codes.py`.
