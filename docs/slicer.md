# Slicing in Foreman (OrcaSlicer CLI): backend plan

**Status 2026-12-17.** The owner decided that Foreman slices. This replaces "Foreman
doesn't slice" (docs/08, doc 04). This file covers the backend and API only. The UI is
mocked in the design artifact first and built in a later PR.

Facts come from the probe in [orca-probe.md](orca-probe.md) (Orca 2.5.3, Flatpak).

## Owner's rules

- Foreman doesn't care how Orca is installed, only that it is available.
- The slicer is a near-fullscreen popup:
  1. Show one or more parts in 3D.
  2. Pick the face that lies on the bed.
  3. Slice with chosen printer, process and filament.
  4. Show the G-code preview, then Save, Send or Discard.
- Swatches need no popup. Each one is centred on the bed with a fixed process.
- The settings can be listed and changed in Foreman.

## Design

1. **Module `foreman-core::slicer`.**
   - A `SlicerBackend` trait with one implementation now, `LocalCli`.
   - The trait leaves room for a `RemoteWorker` later. Its methods: probe, export
     settings, inspect mesh, slice.
2. **Install-agnostic discovery.**
   - A `Launcher` is a program plus fixed prefix args. Each Orca is found in this order:
     1. the settings override path (`slicer.orca_path`);
     2. `orca-slicer` / `OrcaSlicer` on PATH;
     3. Flatpak `com.orcaslicer.OrcaSlicer`, user install, then system install;
     4. AppImages in `~/Applications`, `~/.local/bin` and `/opt`;
     5. the default install paths on Windows and macOS.
   - **Probe:** the version comes from the first line of `--help`, and must be ≥ 2.5.0.
     Every flag Foreman uses must be present. Capabilities are stored.
   - **API:** reports found/version/how-found, or a not-found reason. There is a re-scan
     endpoint.
   - **Flatpak:** each run passes `--filesystem=<job dir>` and `--filesystem=<datadir>`.
     Never a global override.
3. **Job runner.**
   - A queue that runs one slice at a time, niced on Unix.
   - A wall-clock timeout plus `--mstpp`.
   - The cwd is a per-job temp dir, because Orca writes `result.json` / `00000.log` to
     the cwd. The temp dir is removed on discard.
   - Progress: `--pipe <fifo>` (newline JSON, verified) → event bus (`slice`) →
     `/ws/events`.
   - Reads `result.json` and `plate_N.statistics.json`. Each `warnings[].class` maps to
     a readable reason. Cancel kills the process.
4. **Private Orca datadir** (`<data_dir>/orca/`).
   - `system/*.opc` is copied from the installed Orca's profiles folder. If that folder
     isn't readable (AppImage), it is copied from the owner's Orca config `system/`.
     The copies are refreshed when the Orca version changes.
   - `OrcaSlicer.conf` is a minimal file Foreman writes. The owner's own conf holds
     printer access codes and is never copied.
   - **Foreman presets** are small JSON overlays: `inherits` a system or user parent,
     plus `version` and `*_settings_id`.
   - Overlays must sit in `user/default/{machine,process,filament}/`. With no one
     signed in, that is the only user folder Orca loads, and it resolves `inherits`
     only for presets it loaded as user presets. `imported-presets.json` tells
     imported presets apart from Foreman's own.
   - A user preset's `inherits` must name a **system** preset: Orca refuses a user
     preset that inherits another user preset ("The input preset file is invalid").
     An overlay on an imported preset therefore copies that preset's values (and
     those of any user presets above it) and inherits its system parent.
   - Foreman never writes to the owner's Orca folders.
   - **Import:** the owner's user presets are copied from Orca's data folder. Upload
     takes `.orca_printer`, `.orca_filament`, `.zip` and `.json` files.
   - **Preset list:** the names come from one `--debug 5` run at startup and on
     re-scan (about 1 s; 12 152 presets with Orca 2.5.3). Orca logs every system preset
     it loads. The list is kept in memory.
5. **Printer mapping, per nozzle size.** For each nozzle size, a Foreman printer is
   mapped to:
   - a machine preset;
   - a default process and the allowed processes;
   - a swatch process.

   Foreman auto-suggests a mapping from the printer model (Bambu serial prefix, Marlin
   settings, `slicer_profiles`) and the nozzle. Saving a printer's first mapping also
   sets up the machine's other nozzle sizes that Orca has presets for (A1: 0.2, 0.4,
   0.6, 0.8), each with its own default process. Stored in `slicer_printer`, keyed by
   printer and nozzle (migration `0033_slicer`).

   A slice uses the nozzle the request names, else the printer's current one:
   - Bambu: the nozzle the printer reports;
   - others: the last nozzle sliced for (`slicer_last_nozzle`), then the configured one;
   - then the only nozzle set up, else 0.4.

   Slicing for a nozzle the printer doesn't report fitted adds a `nozzle_not_fitted`
   warning. The saved file carries `nozzle_diameter`, so Send's existing nozzle check
   (`compat.rs`, verdict `Nozzle`) refuses it on a printer with another nozzle.
6. **Filament resolution.**
   - For a printer slot: its spool → Spoolman filament → `orca_profile()` (the exporter
     already picks the OrcaFilamentLibrary parent from `orcaslicer_config` ids or
     material/vendor).
   - A filament id or a spool id resolves the same way. A preset name is used as it is.
   - Otherwise a Generic preset of the material, marked `guessed`.
   - Each slice gets its own overlay. It takes `default_filament_colour` from the spool,
     and flow, shrinkage and temperatures from the filament's calibration fields. Base
     presets are never modified.
7. **Slice request.**
   - **Parts:** Library STL or 3MF ids, each with copies (`--clone-objects`, never
     `--repetitions`, which fails) and an optional ground face.
   - **Ground face:** `{"by":"normal"}` is baked per part by Foreman (face normal →
     −Z, dropped to z=0) into the job's copy of the STL; Orient is then off.
     `{"by":"point"}` and `{"by":"largest"}` go to Orca (`--ground-face-point`,
     `--ground-largest-face`), which applies them to every object, so they are
     accepted only when the slice has one part.
   - Models are copied into the job folder: a Flatpak Orca is granted that folder
     and the datadir only, never the Library.
   - **Options:** arrange on/off, orient on/off, printer, process, filament per part.
   - **Settings overrides** are written into per-slice process/machine overlays, not
     passed as CLI flags.
   - **Output:** a pending `.gcode.3mf`. **Save** puts it in the Library folder
     `Sliced`, recording its sources and settings in `slice_output`. Bambu printers
     get the `.gcode.3mf`; others get `.gcode` (one file per plate); `format` picks
     either. **Discard** removes it. Send uses the existing Send flow on the saved
     file. A finished job is written to `job.json` in its folder
     (`<data_dir>/slicing/<id>/`), so pending results survive a server restart.
     Finished jobs and their files expire 24 h after they finish (checked at startup
     and hourly); unfinished ones are dropped at startup.
   - An inspect endpoint runs `--inspect-mesh` for the face picker.
8. **Settings list.**
   - `--export-settings` (a separate call) for a printer/process/filament combination,
     returned as key/value pairs.
   - A schema (label, tooltip, type, min/max, enum, category) generated by
     `cargo xtask orca-schema` from Orca's `PrintConfig.cpp`, committed as JSON.
9. **Swatch direct path.**
   - The swatch STL is generated, then moved so it is centred on the target bed (bed from
     the machine's exported `printable_area`).
   - It is sliced with the mapping's swatch process, `--arrange 0`, and the swatch
     filament's own overlay.
   - The centred STL is kept in the Library folder `Swatches/STL`; the result is saved
     to `Sliced/Swatches` and ready to Send. With `"wait": true` (the default) the call
     answers once it is saved.
10. **Tests.**
    - A fake `orca-slicer` script (canned result.json, statistics and gcode.3mf; can
      fail or hang) covers the runner, timeout, cancel and discovery order.
    - One real-Orca integration test, gated by `FOREMAN_REAL_ORCA=1`, slices a cube for
      the A1 and for Klipper generic.

    - `bash scripts/slicing-check.sh` runs the whole API against the Orca installed
      here, on a scratch server with drivers and Spoolman off (no printer is touched).

## API (as built)

| Call | What it does |
|---|---|
| `GET /api/slicing/status` | Orca found or not, version, how found, why not; profile version; preset count; queue |
| `POST /api/slicing/rescan` | Search again (after installing or updating Orca) |
| `PUT /api/slicing/config` | `{orca_path}`: an Orca program tried first (empty = search only) |
| `GET /api/slicing/presets` | Machine / process / filament presets (system, imported, Foreman) |
| `POST /api/slicing/presets/import` | Copy the owner's Orca user presets (read only) |
| `POST /api/slicing/presets/upload?name=` | A `.orca_printer` / `.orca_filament` / `.zip` / `.json` bundle (raw body) |
| `GET /api/slicing/printers` | Every printer's mapping |
| `GET`/`PUT`/`DELETE /api/slicing/printers/{id}` | Per nozzle size: the mapping, Foreman's suggestion, the processes that fit; the fitted and current nozzle. `PUT` saves one nozzle (`nozzle`, else read from the preset name); `DELETE ?nozzle=0.6` removes one size, without it all |
| `GET /api/slicing/printers/{id}/processes?nozzle=` | The qualities offered at a nozzle (default: the current one) |
| `POST /api/slicing/inspect` | `{library_id}` → Orca's `--inspect-mesh` (size, flat faces) |
| `POST /api/slicing/settings` | Merged settings for printer / presets / filaments / overrides |
| `GET /api/slicing/schema` | Every setting: label, tooltip, type, limits, choices, owning preset |
| `GET`/`POST /api/slicing/jobs` | Slice jobs / start one (`SliceRequest`) |
| `GET`/`DELETE /api/slicing/jobs/{id}` | One job / discard it |
| `POST /api/slicing/jobs/{id}/cancel` | Stop a queued or running slice |
| `POST /api/slicing/jobs/{id}/save` | `{format?, folder?}` → Library |
| `GET /api/slicing/jobs/{id}/gcode?plate=N` | G-code of a plate (preview) |
| `GET /api/slicing/jobs/{id}/file` | The pending `.gcode.3mf` |
| `POST /api/slicing/swatch` | `{printer_id, filament, line1?, line2?, wait?}` |

Job changes go out on `/ws/events` as `slice_job` events (topic `slice`) carrying the
whole job, progress included.

## The UI (as built)

- **Slicer popup** (`frontend/src/slicer/SlicerWorkspace.tsx`), the approved mock. Prepare: a 400 px left panel (printer dropdown with fit note, nozzle sizes with the fitted one marked, part cards with copies and filament, Quality + Support / Strength / Adhesion tabs, an "All settings" drawer from the Orca schema) beside the bed drawn to scale (`prepareStage.ts`: lay on face, largest face down, X/Y/Z 90°, auto-arrange / auto-orient). Slicing: progress over the bed. Result: the G-code preview, time / grams / plates / layers, grams per spool, the changes, warnings; Back to edit, Discard, Save, Send…
- **Doors:** Library "Slice" on STL / 3MF (desktop and phone), the Send dialog's "Slice first" (a model picked) and "Slice a model" link, models dropped on any page (uploaded to Library › Models).
- **Settings → Slicing:** Orca status, search again, program path, copy / upload presets, each printer's profile per nozzle size.
- **Tools → Swatches:** "Make swatch" (sliced on the server, then the Send dialog) and "Edit in Slicer".
- **Not in the UI:** face tools on 3MF parts (their own orientation is kept); Z turns only change the preview (arrange places parts).
- Check: `bash scripts/slicer-ui-check.sh` (scratch server, made-up printers, real Orca; shots in `.dev-logs/slicer-ui/`).

## Not in this PR

- The remote worker.
- Multi-filament painting.
