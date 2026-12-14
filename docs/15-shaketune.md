# Shake&Tune: resonance history, notes and overlays (doc 15)

Target: Klippain Shake&Tune v6.0.0 (tag 354ee4b, 2026-01-16, github.com/Frix-x/klippain-shaketune). Klipper printers only (driver moonraker). Shake&Tune is GPL-3.0, same as Foreman: ported maths gets a line in THIRD_PARTY_NOTICES.md.

## 1. What Shake&Tune does on the printer
Klipper plugin ([shaketune] section) registering 5 G-code commands. Each moves the toolhead, records the accelerometer, writes a PNG graph and optionally raw data.
- AXES_SHAPER_CALIBRATION: resonance sweep per axis. Params AXIS=all, FREQ_START/END, HZ_PER_SEC=1, ACCEL_PER_HZ, SCV, MAX_SMOOTHING, Z_HEIGHT, ACCEL_CHIP. Output input_shaper/inputshaper_YYYYMMDD_HHMMSS_X and _Y. Console: "Recommended filters:" then "-> Best shaper: MZV @ 52.4 Hz" or "-> For performance: ..." + "-> For low vibrations: ...", each "(with a damping ratio of 0.071)".
- COMPARE_BELTS_RESPONSES: sweep along belt A (1,-1) and B (1,1). Output belts/beltscomparison_YYYYMMDD_HHMMSS. Console: "Belts estimated similarity: 93.4%", "Mechanical health: Excellent mechanical health".
- CREATE_VIBRATIONS_PROFILE: SIZE=100, MAX_SPEED=200, SPEED_INCREMENT=2, ACCEL=3000. Output vibrations/. Console: "Machine estimated vibration symmetry: N%", lowest vibration speed and angle ranges, TMC mismatch warning.
- AXES_MAP_CALIBRATION: output axes_map/, console prints detected axes_map.
- EXCITATE_AXIS_AT_FREQ: output static_freq/.

Config ([shaketune]): result_folder default ~/printer_data/config/ShakeTune_results (Moonraker root config, path ShakeTune_results/<subfolder>/; read real value from configfile.settings.shaketune). number_of_results_to_keep: 10 (printer deletes old runs, so Foreman archives on sight). keep_raw_data: False (only PNG kept; overlays need raw). show_macros_in_webui: True (if False commands are prefixed with _). max_freq: 200.

Raw .stdata: zstd-compressed text, one JSON object per line {"name": "<label>", "samples": [[t, ax, ay, az], ...]}. Shaper: one measurement per file. Belts: two measurements, belt letter = part after "_" in name. Legacy Klipper CSVs have header "#time,accel_x,accel_y,accel_z".

Maths to port (Rust, unit-tested): PSD = Klipper shaper_calibrate.calc_freq_response: fs=N/T, M = 1 << bit_length(int(fs*0.5 - 1)), Welch with Kaiser(beta 6) window, overlap M/2, mean detrend per window, scale 1/sum(w^2)/fs, x2 except DC and last bin, average; psd_all = px+py+pz. Peak + damping = Shake&Tune compute_mechanical_parameters (half-power bandwidth, zeta = sqrt(0.5 - sqrt(1/(4+4bw1-bw2)))). Belts: interpolate both PSDs onto 500 points 0..max_freq, detect_peaks (window 20, vicinity 15), pair peaks (threshold min(median+1.5*IQR, 10 Hz)), similarity = Pearson corr *100 clipped 0-100 (corexy/corexz only), MHI with the 6 text bands. Read the Python in klippain-shaketune v6.0.0 (shaketune/helpers/common_func.py, graph_creators/computations/belts_computation.py) for exact details. Shaper recommendation: do NOT port Klipper's shaper fitting; take it from console lines (notify_gcode_response live, server.gcode_store after); if missed, mark "not captured". Vibrations profile v1: PNG + console summary only.

## 2. Workflows
- **W-ST1 Archive every run:** on connect read configfile.settings.shaketune -> capability. Scan result folder on connect and on notify_filelist_changed. New PNG -> copy PNG + same-stem .stdata/CSV into Foreman data dir shaketune/<printer_id>/<kind>/, create run row, idempotent on (printer, kind, stem). Compute curves + metrics from raw, store downsampled curves (<=1000 points) as JSON on the run; keep raw for recompute. Attach console summary. keep_raw_data false -> one Attention item per printer.
- **W-ST2 Notes and history:** each run has editable note (who/when), reusable tags, baseline flag (one per printer per kind), context (params, firmware, S&T version, maintenance done since previous run). Imported runs get source "imported". Deleting a run removes only Foreman's copy.
- **W-ST3 Compare/overlay (ST-2):** 2-8 runs same kind, cross-printer allowed, log/linear, normalise, peaks, zoom, hover readout, compare with baseline/previous, PNG tab.
- **W-ST4 Trends (ST-2):** belts similarity/MHI, shaper peak Hz/damping/recommended freq over time, tag and maintenance markers.
- **W-ST5 Start tests from Foreman (ST-3):** not in this PR.

## 3. Data model (one migration)
shaketune_run: id, printer_id, kind (shaper_x, shaper_y, belts, vibrations, axes_map, static_freq), stem, ran_at, imported_at, source (watched/imported), params_json, console_json, metrics_json, curves_json, png_path, raw_path, st_version, note, note_by, note_at, is_baseline. shaketune_tag (id, name unique), shaketune_run_tag (run_id, tag_id).

API: GET /api/shaketune/runs?printer=&kind=, GET /api/shaketune/runs/{id} (+ /png, /raw), PATCH /api/shaketune/runs/{id} (note, tags, baseline), POST /api/shaketune/runs/{id}/recompute, POST /api/printers/{id}/shaketune/scan. (compare, trends, run come in ST-2/ST-3.)

## 4. UI
Calibration > Resonance tab: printer picker, run list left, run view right. Printer page: small Resonance card on Klipper printers with shaketune. Phone: list then run.

## 5. ST-1 as built (2026-12-14)
- HellV0, read-only scan: Shake&Tune v6.0.0, corexy, max_freq 120, keep_raw_data False. Two runs copied (shaper X and Y, 2026-02-19, 2.8 MB PNG each), no .stdata or CSV, so real raw sizes are still unmeasured. No belts or vibrations results there.
- Console lines come from `server.gcode_store` at scan time (matched to the PNG's write time); no live `notify_gcode_response` listener. Runs older than the console history say "not captured".
- Migration is 0032 (0031 belongs to the slicer key branch).
- Not built: the Resonance card on the printer page. Curves can be toggled per axis or belt; log/linear, zoom and comparing runs are ST-2.

## 5b. ST-2 as built (2026-12-14)
- Real HellV0 shaper runs with raw data: peaks X 89.4 Hz, Y 67.8 and 98.6 Hz, damping 0.110 and 0.060, equal to Shake&Tune's console. `.stdata` is about 4 MB per axis.
- Belts maths is not yet checked against a real run: HellV0 shut down ("Timer too close") during the first one.
- New results are only downloaded while the printer is idle (`idle_timeout` and `print_stats`); a busy printer is retried every 60 s. Downloading loads the same computer that feeds the motion.
- API: `GET /api/shaketune/compare?ids=` and `/trends?printer=`. A run is comparable while its curves are stored, so pruning raw data does not remove it from comparisons.
- Line styles are four Fieldwork inks, then the same four dashed, numbered in the legend. With both belts shown, belt B is faded.
- Trends show belt similarity and X/Y peak; completed service tasks are vertical markers. Damping and recommended frequency are in the compare table, not the trends.

## 5c. Rework after first use (2026-12-14)
Replaces the layout in sections 4 and 6, and the "do NOT port Klipper's shaper fitting" rule in section 2: console capture left imported runs without recommendations.

- The fit is ported (`foreman-core/src/shaper.rs`) and computed from the raw data; console lines are only the fallback. On both real HellV0 runs all ten table rows and both recommendations equal the printer's own graphs (pinned by `shaper_tests.rs`).
- Klipper builds `v0.13.0-273` to `v0.13.0-593` have a missing comma in 3HUMP_EI (fixed upstream in `0d1445a723`). Foreman reproduces it for those builds, because that is what the printer runs.
- The fit depends on `square_corner_velocity`; runs analysed while it was unknown assume 5.0, say so, and are redone when the printer connects. Stored runs are recomputed once on startup (`ANALYSIS_VERSION`).
- Tools → Resonance is its own tab (Calibration is now called Calistar). One printer picker; runs checked on the left are drawn at once, X and Y together. Under the chart: peak and recommended shaper over time, then each run's table, note, tags and baseline. The printer's PNG opens in a dialog. "Keep raw data" is in Settings → Printers.
- Not built: the spectrogram.

## 6. Brief: ST-1
Branch shaketune-archive from main. HellV0 is read-only: list and download its existing ShakeTune_results files only, run no commands, write no config.

1. Capability: on Moonraker connect read configfile.settings.shaketune (result_folder, number_of_results_to_keep, keep_raw_data, show_macros_in_webui). Add to PrinterCapabilities.
2. Archive: scan on connect and on notify_filelist_changed. Each new PNG plus same-stem .stdata or CSV copied into Foreman's data dir, shaketune_run row, idempotent on printer+kind+stem. Never delete printer files.
3. Maths in foreman-core/src/shaketune.rs, pure functions: .stdata reader (zstd, JSON lines), legacy CSV reader, PSD, mechanical parameters, belts pairing, similarity, MHI. Unit tests with synthetic signals (known sine peaks), expected numbers derived from Shake&Tune's Python with a comment saying how.
4. Console capture: parse Recommended filters, Belts estimated similarity, Mechanical health, vibration symmetry lines into console_json.
5. One migration (section 3) + API from section 3.
6. UI: Calibration > Resonance tab: printer picker, run list (date, kind, key metric, tags, note excerpt), run view with original PNG and PSD chart from curves_json, editable note, tag chips, baseline toggle. Shared PageHeader/FilterBar/EmptyState. Phone: list then run.
7. keep_raw_data false: Attention item explaining overlays need raw data. No config write in this PR.
   - 7b. Setting: keep raw files for the last N runs per printer (default 20); PNG, curves and notes kept forever.
8. Live read-only check: scan HellV0, report runs archived per kind, raw data present or not, real .stdata size per kind.

Add Shake&Tune to THIRD_PARTY_NOTICES.md. Edit, fmt and commit as separate steps. check-all, PR, 4-line report. Don't merge.
