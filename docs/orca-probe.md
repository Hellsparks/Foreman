# OrcaSlicer CLI probe (2026-12-17)

A read-only probe for the planned "slice in Foreman" feature. No printer was touched, and
the owner's Orca folders were only read and copied from. The scratch output is in
`.dev-logs/orca/` (gitignored). To rerun it: `bash scripts/orca-probe.sh`, which calls
`scripts/orca-run.sh` once per case. Both scripts need the private datadir that is
described below.

## Install found

| Where | Result |
|---|---|
| PATH (`orca-slicer`, `OrcaSlicer`, `orcaslicer`) | none |
| `~/Applications`, `~/.local/bin`, `/opt` | none |
| Flatpak, user install | none |
| Flatpak, system install | `com.orcaslicer.OrcaSlicer` **2.5.3** (flathub stable, 2026-11-28) |

- Flatpak permissions include `filesystems=home;host;/mnt;/media;/run/media;…`, `network`
  and `devices=all`.
- No sandbox file-access errors came up. `orca-run.sh` still passes
  `--filesystem=.dev-logs/orca` on each run, so it does not depend on that grant. That is
  the per-run form to use, never a global override.
- The CLI is `flatpak run --command=orca-slicer com.orcaslicer.OrcaSlicer …`. The first
  line of `--help` is `OrcaSlicer-2.5.3:`, which is usable as a version probe.
- Every run here took 0.2–2.5 s of wall time, Flatpak start included.

## Profiles: how the CLI resolves them (the main finding)

- In 2.5.x the bundled system profiles are no longer JSON. Each vendor is a packed cache
  file in `<install>/share/OrcaSlicer/profiles/<Vendor>.opc`, starting with the magic
  bytes `ZCRO`. The A1 / "0.20mm Standard @BBL A1" / "Bambu PLA Basic @BBL A1" JSON
  therefore **cannot be copied out**: there is nothing to copy.
- `--load-settings` / `--load-filaments` do resolve `inherits` against those caches, but
  only when all three of these hold:
  1. `--datadir <d>` has `<d>/system/` holding the `.opc` files. I copied them from the
     install. Without that folder the run fails with a `directory_iterator` error on
     `<d>/system`.
  2. The preset file sits in the datadir's user tree,
     `<d>/user/default/{machine,process,filament}/<name>.json`. With no one signed in,
     `default` is the only user folder Orca loads; the probe happened to use it, and
     `user/foreman/` was found to fail later. The same file anywhere
     else fails with `Preset was not found in the loaded bundle`, exit 251.
  3. The file carries `version` (for example `"2.8.0.16"`) and its
     `printer_settings_id` / `print_settings_id` / `filament_settings_id`. Without them the
     same error appears. `type` can be left out, because the folder sets it. Without
     `type` and outside the user tree, the error is `Preset type could not be resolved`.
     A file with no `from` key is refused (`from unsupported`); `"from": "User"` works.
- `<d>/OrcaSlicer.conf` can be a minimal file I wrote (just `models`). The owner's
  conf holds printer access codes and was **not** copied.
- So Foreman can keep its own presets as small stubs (`inherits` plus overrides) in a
  private datadir and never needs the full JSON. Orca stays the source of truth for the
  system values.

## Steps

| # | Case | Exit | result.json | statistics | thumbnail | Result |
|---|---|---|---|---|---|---|
| 1 | Find installs | – | – | – | – | Flatpak system 2.5.3 only (above). It is newer than 2.5.0, so the probe went ahead. |
| 2 | `--help` | 0 | – | – | – | Saved to `.dev-logs/orca/help.txt` (128 lines). |
| 3a | 20 mm cube, A1 0.4 + 0.20mm Standard @BBL A1 + Bambu PLA Basic @BBL A1 | 0 | `Success.`, 1 plate, `warnings: []` | yes | rendered (not blank) | Marlin flavour, bed 256×256, 220 °C, 100 layers, 1176 s, 3.70 g. Cube centred at 118–138 (bed centre 128). |
| 3b | Same cube, Custom "MyKlipper 0.4 nozzle" + 0.20mm Standard @MyKlipper + Generic PLA | 0 | `Success.` | yes | rendered | Klipper flavour, bed 250×250, `EXCLUDE_OBJECT_DEFINE … CENTER=125,125`, 901 s, 4.01 g. Sim's real bed size is not in docs/test-printers.md. I did not query Sim (probe rule), so this uses the generic profile. |
| 4 | Owner's `A1 0.4 - Foreman` user preset (`inherits: Bambu Lab A1 0.4 nozzle`, no `type`), copied into the private datadir | 0 | `Success.` | yes | rendered | **Inheritance resolved**: `printer_settings_id = A1 0.4 - Foreman`, A1 bed 256×256, A1 start G-code. Output is the same as 3a. |
| 5 | 40 copies | `--repetitions 40`: 254 | `Invalid parameters to the slicer.` | – | – | `--repetitions` is refused with `--slice 0` and with `--slice 1` (log: `can not set repetitions when slice all`). `--clone-objects 40` works: exit 0, **1 plate**, 40 objects, 4 h 0 m, 145.5 g. `--clone-objects 150` gives **2 plates** (121 + 29), `plate_1.gcode` and `plate_2.gcode`, with 2 `sliced_plates` in result.json. Arrange spills onto new plates by itself. |
| 6 | L-part (60×20×40, short leg end face 10×20 at z=40), `--inspect-mesh`, then `--ground-face-point 5,10,40` | 0 / 0 | `Success.` | yes | rendered, shows the L upside down | `--inspect-mesh` lists 7 hull planes with normal, area and centre in JSON, plus object and world bboxes. After grounding, the plate footprint is **20×10, area 200 mm²**: it lies on the short leg's end face. 200 layers, 2073 s. |
| 7 | Foreman swatch (`crates/foreman-swatch/assets/swatch_base.stl`, 75×40×3, mesh coords 0..75 × 0..40) | 0 | `Success.` | yes | rendered | With `--arrange 0` the swatch keeps its mesh coordinates: bbox 0.3–74.7 × 0.3–39.7, **the front-left corner, not centred**. I did not pre-translate the STL. With `--arrange 1` it is centred (108–148 × 91–165) and **turned 90°**, because `--align-to-y-axis` is on by default for i3 printers such as the A1. |
| 8 | `--export-settings` for the 3a presets | 0 | – | – | – | **Fully merged**: 1437 lines. It has `printer_model = Bambu Lab A1` plus the A1 start G-code (machine), `print_settings_id`, 15 % infill and 2 walls (process), and `filament_settings_id`, `filament_vendor = Bambu Lab`, 220 °C and cost 15.99 (filament). It cannot be combined with slicing in the same run. |
| 9 | Per run | see above | Written on Linux to `--outputdir`. Fields: `return_code`, `error_string`, `sliced_plates[]` (with `sliced_time`, `triangle_count`, `warning_message`), `layer_height`, `wall_loops`, `sparse_infill_density`, `warnings[]`, `strict_mode` | `plate_N.statistics.json` next to the G-code and inside the 3MF: time, weight, length, cost, layer count, per-layer and per-object data | The 3MF has `plate_1.png`, `_small`, `no_light`, `top` and `pick`, all rendered headless | Wall time 0.2–2.5 s per run. |

## What this means for Foreman

- **Finding Orca.** Look for `orca-slicer` on PATH first, then
  `flatpak info com.orcaslicer.OrcaSlicer` (user, then system). Run `--help` and read
  the first line for the version. How Orca is installed only changes the command prefix
  and the `profiles/` folder that the `.opc` files are copied from.
- **Private datadir.** Foreman owns a datadir with `system/*.opc` copied from the
  install (refreshed when the Orca version changes), a minimal `OrcaSlicer.conf`, and
  `user/foreman/{machine,process,filament}/` stubs. Foreman never writes to the owner's
  Orca folder. It can import the owner's user presets by copying them into that tree.
- **Settings list in Foreman.** `--export-settings` gives the full merged key/value set
  for any machine + process + filament combination. That set is the "list of settings"
  to show. An edit is saved as an override key in Foreman's stub, which keeps `inherits`.
- **Slice flow.** For the slicer popup:
  - `--ground-face-point` with a face centre from `--inspect-mesh` covers "pick the face
    that lies on the bed".
  - `--arrange 1`, plus `--clone-objects` for copies, gives auto-arrange and new plates
    on overflow.
  - `--export-3mf … --export-statistics` gives the G-code, thumbnails and time/weight
    for the preview.
  - The `.gcode.3mf` goes straight to Bambu printers. `plate_N.gcode` goes to Klipper.
  - Avoid `--repetitions`.
- **Swatches.** Use `--arrange 1` with `--align-to-y-axis` set explicitly, because the
  default turns the swatch 90° on the A1. The other option is for the swatch generator
  to emit the STL already centred on the target bed and slice with `--arrange 0`.
- **Not verified here.** I did not check whether `--align-to-y-axis` takes an off value,
  and I did not test multi-filament (`--load-filament-ids`) or plate-specific bed type.
