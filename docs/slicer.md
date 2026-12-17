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
   - Foreman never writes to the owner's Orca folders.
   - **Import:** the owner's user presets are copied from Orca's data folder. Upload
     takes `.orca_printer`, `.orca_filament`, `.zip` and `.json` files.
   - **Preset list:** the names come from one `--debug 5` run per Orca version. Orca
     logs every system preset it loads. The list is cached in the datadir.
5. **Printer mapping.** Each Foreman printer is mapped to:
   - a machine preset and nozzle;
   - a default process and the allowed processes;
   - a swatch process.

   Foreman auto-suggests a mapping from the printer model (Bambu serial prefix, Marlin
   settings, `slicer_profiles`) and the nozzle. The mapping is stored in the DB
   (migration `0033_slicer`).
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
   - **Ground face:** a single part uses `--ground-face-point`. With several parts, each
     STL part is rotated by Foreman (face normal → −Z, dropped to z=0) into a temp STL.
   - **Options:** arrange on/off, orient on/off, printer, process, filament per part.
   - **Settings overrides** are written into per-slice process/machine overlays, not
     passed as CLI flags.
   - **Output:** a pending `.gcode.3mf`. **Save** puts it in the Library folder
     `Sliced`, recording its sources and settings in `slice_output`. **Discard** removes
     it. Send uses the existing Send flow on the saved file.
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
   - The result is saved to the Library and ready to Send.
10. **Tests.**
    - A fake `orca-slicer` script (canned result.json, statistics and gcode.3mf; can
      fail or hang) covers the runner, timeout, cancel and discovery order.
    - One real-Orca integration test, gated by `FOREMAN_REAL_ORCA=1`, slices a cube for
      the A1 and for Klipper generic.

## Not in this PR

- The UI: the popup, 3D face picking, G-code preview wiring and settings editor.
- The remote worker.
- Multi-filament painting.
