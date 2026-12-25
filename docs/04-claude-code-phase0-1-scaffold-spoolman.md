# Claude Code brief — Phase 0 (scaffold) + Phase 1 (spoolman-rs)

Give this file to Claude Code in a **new, empty repo**, together with docs 01–03 from this project. Work session by session; tick boxes and commit after each one.

---

## Context (read first)
- Rewrite of `Hellsparks/Foreman-overview` (Node/Express + React). Old repo = **reference only**: read it for behaviour, never copy its structure.
- **Rule:** if it isn't frontend, it's Rust. Frontend = Vite + React + TypeScript, styled only with Fieldwork (`DESIGN.md`, `tokens.css` from `Hellsparks/Fieldwork-designtemplate`).
- Architecture (decided): one Rust core, three shells — `foreman-server` (headless, axum), `foreman-desktop` (Tauri 2, embeds the server or connects to a remote one), Tauri mobile later. All data over HTTP + one WebSocket event stream; Tauri IPC only for native features.
- No Docker self-management, no Python, no Node at runtime.
- v1 printer drivers: Klipper/Moonraker, OctoPrint, Duet, **Bambu (built last)** — Bambu supports Developer Mode (unsigned MQTT/FTPS) and signed mode for normal firmware (RSA-signed MQTT with a user-supplied cert/key loaded from config, never committed to the repo). Not in this brief. **Update 2026-11-10:** Bambu Cloud via Bambu's own network plugin, several accounts — see doc 01 D11 and doc 05 Phase 2C.
- Owner's dev machine: CachyOS, KDE, Wayland, NVIDIA, **fish shell**. Second machine: Windows 11.

## Working rules
1. Every command in docs/README must work in **fish** and on Windows. Use `cargo` aliases (`.cargo/config.toml`) and `npm` scripts. No bash-only scripts, no `export VAR=…` instructions.
2. Before each commit: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and frontend `npm run build` + tests if they were touched.
3. No `unwrap()`/`expect()` in server code paths. Errors via `thiserror`, logs via `tracing`.
4. Small commits, one checkbox (or a few) per commit. Update this file's checkboxes.
5. If something in this brief turns out wrong (API detail, upstream behaviour), **upstream source wins**; note the correction at the bottom of this file.

---

## Phase 0 — Scaffold

### 0.1 Repo layout
```
Cargo.toml                  (workspace)
crates/
  foreman-core/             (empty lib for now: config, error, event bus types)
  spoolman-rs/              (lib + bin `spoolman-rs`)
  foreman-server/           (bin: axum, serves API + frontend + mounts spoolman-rs)
  foreman-desktop/          (Tauri 2 app; src-tauri lives here)
frontend/                   (Vite + React + TS)
  src/design/               (copied Fieldwork tokens.css + DESIGN.md + AGENTS.md, unmodified)
docs/                       (docs 01–04 copied in)
.cargo/config.toml          (aliases)
.github/workflows/ci.yml
CLAUDE.md                   (rules above + pointers to docs/)
```
- [x] Workspace compiles; `cargo test` green with placeholder tests.
- [x] `CLAUDE.md` written: rules above, layout, "read docs/ before feature work", Fieldwork rules (tokens only, no other UI kit, no per-printer themes).

### 0.2 foreman-server skeleton
- [x] axum server: `GET /api/health` → `{status, version}`; static file serving of `frontend/dist` with SPA fallback.
- [x] `GET /ws/events` WebSocket that broadcasts from a `tokio::sync::broadcast` bus (send a heartbeat event every 10 s for now).
- [x] Config from file + env (port, data dir, DB URL). Defaults work with zero config. Data dir under the OS's standard app-data location.
- [x] Graceful shutdown on Ctrl+C / SIGTERM.

### 0.3 Frontend skeleton
- [x] Vite + React + TS app, imports `src/design/tokens.css` once; sets `data-fw-theme` / `data-fw-mode` on `<html>`; theme + mode switcher persisted locally.
- [x] Empty shell per doc 03 §4: left rail with 8 sections (Fleet, Jobs, Library, Projects, Filament, Service, Tools, Settings), top bar placeholders (search, Scan, Send, Attention), routes with placeholder pages, inspector slot on the right (closed).
- [x] API client module + WebSocket client hook that shows heartbeat connection state in the top bar.
- [x] Dev: Vite proxies `/api` and `/ws` to foreman-server.

### 0.4 Rust → TypeScript types
- [x] Use **ts-rs** on API DTOs (`#[derive(TS)]`), export to `frontend/src/api/types/` via a `cargo` alias (e.g. `cargo gen-types`). CI fails if generated types are out of date.
  - Why ts-rs: data travels over HTTP, not Tauri commands; ts-rs has stable releases. Specta/tauri-specta may be used later only for the few Tauri-native commands.

### 0.5 Tauri desktop shell
- [ ] Tauri 2 app loading the same frontend build.
- [ ] Mode A "this machine is the server": starts foreman-server in-process (tokio task) on a local port, then opens the window.
- [ ] Mode B "connect to server": URL field, stores choice, frontend talks to that URL.
- [ ] Builds on Linux (Wayland) and Windows. Note any NVIDIA/Wayland WebKitGTK workarounds needed in README.

### 0.6 CI
- [x] GitHub Actions: fmt, clippy, test (Linux + Windows), frontend build, type-gen check.

**Phase 0 done =** `cargo run -p foreman-server` serves the empty shell with a live WS indicator; desktop app opens the same shell in both modes; CI green.

---

## Phase 1 — spoolman-rs (drop-in Spoolman replacement)

### Goal
A Rust implementation of Spoolman's HTTP + WebSocket API that existing clients cannot tell apart from the real one, running on an **existing Spoolman database unchanged**, on **SQLite, PostgreSQL and MySQL/MariaDB** (CockroachDB best effort via the Postgres driver).

Clients that must keep working: Moonraker `[spoolman]` (uses Spoolman's websocket + REST, incl. usage reports), Mainsail/Fluidd/KlipperScreen spool UIs (via Moonraker proxy), OctoPrint-Spoolman plugin, Home Assistant integrations, nfc2klipper-style tag readers (scan relay).

### Pinned upstream
- **Target: `Donkie/Spoolman` tag `v0.27.1`.** Clone it into `vendor/spoolman-upstream/` (gitignored, fetched by a script/alias) for reference and tests. Do not vendor its code into the build.
- Contract sources, in order of authority: `spoolman/api/v1/*.py` (routes, params, filters, sorting, pagination), `spoolman/database/*.py` (queries + weight logic), `spoolman/ws.py` (websocket subscription tree + event shape), `migrations/versions/*.py` (schema), `spoolman/env.py` (env vars), `tests_integration/`.
- Export upstream's OpenAPI JSON from a running upstream instance and commit it as `crates/spoolman-rs/tests/fixtures/openapi-v0.27.1.json`; add a test that diffs our route list against it.

### 1.1 Database layer
- [x] `sqlx` with SQLite, Postgres, MySQL, tls-rustls, any features; `Db` holds `AnyPool` + `Engine` enum; per-engine SQL in each `Migration`.
- [x] Schema identical to upstream at alembic head of v0.27.1 (tables: `vendor`, `filament`, `spool`, `setting`, `vendor_field`, `filament_field`, `spool_field`, `tag`, plus `alembic_version`).
- [x] Startup check: read `alembic_version`.
  - equals our known head → run.
  - older known revision → apply the equivalent migrations (ported per engine) and write the same `alembic_version` values Alembic would, so the DB can still be opened by Python Spoolman.
  - unknown/newer → refuse to start with a clear message.
- [ ] Fresh DB created by spoolman-rs must be openable by upstream Python Spoolman v0.27.1 (test this — deferred to 1.5 integration gate, requires a running Python Spoolman).
- [x] Respect upstream env vars (`SPOOLMAN_DB_TYPE`, `SPOOLMAN_DB_HOST`, `_PORT`, `_NAME`, `_USERNAME`, `_PASSWORD`/`_PASSWORD_FILE`, `SPOOLMAN_DIR_DATA`, `SPOOLMAN_BASE_PATH`, `SPOOLMAN_HOST`, `SPOOLMAN_PORT`, `SPOOLMAN_AUTOMATIC_BACKUP`, `SPOOLMAN_DIR_LOGS`, `SPOOLMAN_DIR_BACKUPS` — full list confirmed from `env.py`). Default SQLite path matches upstream's default location (`~/.local/share/spoolman/spoolman.db` on Linux).

### 1.2 REST API (`{base_path}/api/v1`)
- [x] vendor, filament, spool CRUD with upstream filtering (comma lists, empty-value semantics, extra-field filters), sorting, pagination (incl. total-count header — check upstream for exact name). Extra fields now populated from `*_field` tables in all responses.
- [x] spool `use` (by weight and by length → weight via density/diameter) and `measure`; first/last used timestamps.
- [x] extra fields (`/field/{entity}/{key}`): definitions in `setting`, values JSON-encoded in `*_field` tables. Basic validation (choice field requires choices/multi_choice; type/multi_choice cannot change).
- [x] settings (`/setting`, `/setting/{key}`), info (`/info`), health (`/health`), find endpoints (`/material`, `/location`, `/lot-number`, `/article-number`), location rename (`PATCH /location/{location}`).
- [x] search (`GET /search`), externaldb stubs (`/external/filament`, `/external/filament/search`, `/external/material`), tags (NFC link/unlink: `POST /spool/{id}/tag`, `DELETE /spool/{id}/tag/{uid}`) and scan relay (`POST /tag/scan`, `GET /tag/reader`).
- [x] archived spool filter + backup endpoint, export.
- [x] Error responses match upstream status codes and body shape.

### 1.3 WebSockets
- [x] Same paths and subscription tree as `ws.py` (all-events root `/api/v1/`, per-collection `/vendor`|`/filament`|`/spool`, per-item `/{id}`), same event JSON (`{type, resource, date, payload}`), same triggers (added/updated/deleted on CRUD; updated on spool use/measure).
- [x] Scan relay websockets with upstream debounce (3 s) and reader registry semantics (`GET /tag/scan`, `GET /tag/scan/{reader_id}`).

### 1.4 Packaging
- [x] Standalone binary `spoolman-rs` (for people who only want the Spoolman replacement).
- [x] Library mount inside foreman-server on **its own listener port** (configurable) so Moonraker can point at `http://host:<port>` exactly like upstream. Foreman's own UI talks to it in-process.
- [x] No web UI. `GET /` returns a small page pointing to Foreman's Filament section (or a JSON info doc when Accept is JSON).

### 1.5 Compatibility gate (definition of done)
- [ ] Upstream `tests_integration/` suite runs against spoolman-rs (it targets `SPOOLMAN_HOST`/`SPOOLMAN_PORT`) via a cargo alias that starts DB containers (Docker is fine **for tests only**). Green on **SQLite, Postgres, MariaDB**; Cockroach run reported, not blocking.
- [x] Route-list diff vs committed OpenAPI fixture = empty.
- [ ] Migration test: copy of a real older Spoolman SQLite DB (owner will provide one) → starts, migrates, data intact, opens in upstream Python afterwards.
- [ ] Moonraker smoke test: real or containerised Moonraker with `[spoolman] server: http://…` shows `spoolman_connected: true`, active spool set/cleared, usage reports decrease `used_weight`.
- [ ] Load test: 50 concurrent clients with websockets; memory and latency recorded vs upstream (report only).

### 1.6 Foreman-specific extra fields
- [x] On first Foreman start (not in standalone mode), ensure Foreman's extra fields exist exactly as Marathon created them: `url`, `hue_td`, `swatch`, `orcaslicer_config`, `material_modifier` — read `backend/src/routes/setup.js` in the old repo for entity + type of each.

---

## Session plan
| Session | Boxes |
|---|---|
| 1 | 0.1, 0.2 |
| 2 | 0.3, 0.4 |
| 3 | 0.5, 0.6 |
| 4 | 1.1 (SQLite) + startup revision check |
| 5 | 1.1 (Postgres, MySQL) + migration ports |
| 6 | 1.2 vendor/filament/spool + filters/sort/paging |
| 7 | 1.2 use/measure, extra fields, settings, find/export |
| 8 | 1.2 search, externaldb, tags + 1.3 websockets |
| 9 | 1.4 packaging + 1.5 test harness |
| 10 | 1.5 fix-until-green + Moonraker smoke + 1.6 |

## Corrections log
(Claude Code: record any place where this brief disagreed with upstream source, and what you did.)

### Klipper progress is time, read from the G-code — 2026-12-25 (owner's request)
- Klipper reports bytes read out of file size, which is neither time nor filament. When a Klipper print starts, Foreman reads its file from the printer once with [Hellsparks/Rust-Gcode-Stats](https://github.com/Hellsparks/Rust-Gcode-Stats) (`gcode-stats`, the owner's own crate, pinned by commit) and looks up `file_position` in it.
- `progress` is the share of the time; layer, time left, next pause and toolswaps come from the same lookup. Files without the slicer's times get no time left or time until the pause.
- Filament deducted by Foreman follows `tool_progress`, each tool's own share of its filament, not `progress`.
- While the file is read, progress is unknown. If it can't be read, Klipper's byte progress is shown, as before.

### G-code view drawn by gcode-gpu, not @sindarius/gcodeviewer — 2026-12-18 (owner's request)
- `@sindarius/gcodeviewer` cuts every G2/G3 into 0.001 mm pieces, so an arc-fitted file became tens of millions of segments (80 M for an 11 MB plate, 913 M for a 52 MB one) and took minutes to draw. It and Babylon.js are gone.
- The view now uses [Hellsparks/gcode-gpu](https://github.com/Hellsparks/gcode-gpu), the owner's own library. On the server, Rust reads the file once into 40-byte move records, with each arc kept as one record. In the browser, WebGL2 draws each move as an instance, and the shader follows the true arc.
- The server sends that binary, not the G-code text: `GET /api/library/files/{id}/toolpath?plate=N`, `/api/slicing/jobs/{id}/toolpath?plate=N` and `/api/printers/{id}/storage/toolpath?path=`. Responses are gzipped, and cached under `<data>/cache/toolpath/` by file size and modified time.
- The layers, the bed, the filament colours and the playback timing now come from the toolpath's header and records, so the browser never reads the G-code text. Klipper's `file_position` still lines up, because each record keeps the byte offset of its line.
- Check: `bash scripts/gcode-view-check.sh FILE...` (scratch server, endpoints timed, Library view headless).

### Foreman now slices, with the OrcaSlicer CLI — 2026-12-17 (owner's decision)
- "Foreman doesn't slice" (docs/08, the Calistar entry below) no longer holds. Foreman drives an installed OrcaSlicer (2.5.0 or newer, found however it is installed); it does not bundle one. Plan, API and UI: docs/slicer.md; what the CLI does: docs/orca-probe.md.
- Calistar's "Print this star" still looks for an already sliced copy; slicing the STL there is left to the slicer UI PR.
- Orca behaviour found while building, recorded in docs/slicer.md: user presets load only from `user/default/` in the datadir, and a user preset may inherit only a system preset, so Foreman flattens imported presets into its per-slice overlays.

### Spoolman API now guards origins and hosts, as upstream does — 2026-12-13
- Port 7912 refuses writes and websockets from a browser page on another origin (403), unless listed in `SPOOLMAN_CORS_ORIGIN` (`*` turns the check off). Clients that send no `Origin` (Moonraker, OctoPrint, Home Assistant, curl) are unaffected. `SPOOLMAN_ALLOWED_HOSTS` opts in to the host check.
- `POST /api/v1/backup` writes `spoolman.db` + `.1`…`.5` (upstream's names), skipping when unchanged or rotated under 5 minutes ago; before, it copied the live file (without the WAL) to a new timestamped name each call.
- Still differing from upstream, none covered by its suite: no scheduled daily backup (`SPOOLMAN_AUTOMATIC_BACKUP` is read but unused), no `/setting` websockets, `PATCH` with an explicit `null` does not clear a built-in field.
- **SpoolmanDB snapshot bundled (2026-12-13, owner's catalogue request).** `/external/*` follows upstream `externaldb.py` (same URL, `EXTERNAL_DB_*` variables, hourly sync, cache in `<data_dir>/cache`, `query`/`limit`/`offset`, `x-total-count`). Deviation: upstream returns nothing until its first download succeeds; Foreman also ships a gzipped snapshot (`crates/spoolman-rs/data/spoolmandb/`, MIT, ~180 KB) and serves it until a newer download exists, so the catalogue works offline. With another `EXTERNAL_DB_URL`, or an empty one, the snapshot is not used and it behaves as upstream.

### Prusa dialogs, printer-reported filament, bed target — 2026-12-06 (second MK4-emu run)

This follows up the two open FAILs in the entry below, on the owner's list.

**Dialog codes, from Prusa's own list.** Prusa-Error-Codes (`yaml/buddy-error-codes.yaml`, commit `27d6a27`) is GPL v3 with no version pinned. Under GPL §14 any version may be chosen, so it is compatible with Foreman's GPL-3.0-or-later.

It is vendored unmodified in `crates/foreman-core/assets/prusa-error-codes/`, with its LICENSE, a NOTICE, SHA256SUMS, and entries in THIRD_PARTY_NOTICES.md and the README. It is compiled in (`foreman_core::prusa_errors`).

A code is `XXYZZ`, where `XX` is the decimal of upstream's `Printer` id (13 = MK4). 13805 is `PRINT_PREVIEW_WRONG_FILAMENT`: "A filament specified in the G-code is either not loaded or wrong type." This matches help.prusa3d.com/en/13805 as the owner gave it: Change = load another filament, Ok = print anyway, Abort = cancel.

- A dialog that arrives as a code only gets Prusa's title and text, plus a help.prusa3d.com link. A code not in the list shows as "Printer message #<code>".
- The "waiting" Attention item carries the text, the code with its link, and Foreman's context, and is updated when a new dialog comes. The UI shows the printer's own buttons, read live from its status. Only a person presses them; the product never answers a dialog itself.

**Why Send didn't warn before 13805.** Send's verdict only compared the file with the spool assigned in Foreman: E2E PLA on tool 0, file wants PLA, so "ready". An MK4 checks the file against the filament it has itself registered as loaded. MK4-emu reports `---` (none): legacy `/api/printer` `telemetry.material`, and the same in Connect telemetry; v1 status has no such field.

Fix: the PrusaLink driver reads `/api/printer` every 10 s and stops asking on a 404. The new `PrinterStatus.printer_material` carries it, and the Ready reason now says "⚠ printer reports no filament loaded (file wants PLA): it asks on its screen at start".

It is a warning, not a block, because the printer offers "print anyway". For 13805 the Attention item adds Foreman's side, for example: "Foreman_mk4_tiny.gcode wants PLA · Foreman has spool #1 … (PLA …) on tool 0 · the printer reports no filament loaded". The test G-code's header says `; filament_type = PLA` (no colour), and MK4-emu has no filament loaded on its screen.

**connect-set-temp: cause confirmed, fixed.** The guess in the entry below (a target-only message being dropped) was wrong; MK4-emu never sent a target on its own.

`scripts/connect-bed-probe.sh` traced the raw websocket messages:
- the printer sends full telemetry only now and then, about 10 s after a change while the bed temperature moves, and nothing for over 60 s after the 0 target;
- PrusaLink's poll had target 0 all along;
- Foreman's overlay always put the last Connect reading over the fresher poll.

A Connect temperature reading now wins only when it is newer than the poll's. A target or temperature sent alone keeps the other half (unit tests for target-only updates and target 0).

**e2e (only the e2e answers a dialog).** It expects code 13805 explicitly while waiting for a start, answers it with Ok, and logs that it did. Any other dialog stops the run unanswered.

Over Connect, the dialog's event came 0.42 s after the poll reported ATTENTION. One run checked in that gap and failed, so the e2e now gives a Connect dialog 20 s to arrive.

**Runs at 7215329** (e2e grace from 03e323f):

`e2e-sim.sh mk4-emu`, run `e2e-mk4-emu-20261206-025109`: 22 PASS, 1 FAIL.
- `connect-set-temp` PASS.
- `check-ready` showed the new filament warning.
- 13805 was answered Ok by the e2e (logged), and `printing` PASS.
- **FAIL `progress-moves` (open, owner).** 15 s into the print MK4-emu showed code **13828**, "Warning: Hotend fan not spinning. Check it for possible debris, then inspect the wiring.", buttons **[Ok]**. As agreed it was not answered.
- The run's cleanup sent cancel for its own job (204), but the printer stays paused on that job while the warning is open. It is left for the owner.

`e2e-sim.sh` (Sim): 22 PASS, 0 FAIL.

**Seen, not fixed.** A dialog's text and buttons only come with its `STATE_CHANGED` event. After Foreman restarts (or the printer reconnects) while a dialog is open, the item shows no text until the next event. The hotend fan warning on the dev server shows this now.

### Foreman Connect, first live run on MK4-emu — 2026-12-06

`bash scripts/e2e-sim.sh mk4-emu` at a1bc52d, with MK4-emu (firmware 6.6.0+15528) paired over the websocket. Result: 21 PASS, 2 FAIL. Run folder `.dev-logs/scratch/e2e-mk4-emu-20261206-022115`.

**Passed.** These steps worked live for the first time:
- `connect-pair`: the printer's own token was kept.
- `connect-linked`: the link is live over the websocket.
- `connect-console`: M117 finished on the printer.
- Bed target 35 shows up in the printer's telemetry.
- The capabilities match a paired printer.

**FAIL `connect-set-temp` (open).** Both `set_bed_temp` calls answered 204: first to 35, then back to 0. Every status poll for 10 s after the second call still showed target 35, and the printer's actual temperature stayed at 19.3 throughout, since the emulated bed doesn't heat. After the run, the dev server (PrusaLink poll) showed target 0.

Likely cause, not yet verified: `ConnectView::apply` only updates the bed reading when a telemetry message carries `temp_bed`, and then reads `target_bed`. If the firmware only sends values that changed, a message carrying only `target_bed: 0` is dropped and the overlay keeps 35 over the poll. The next step is to log raw telemetry from MK4-emu and update the target on its own.

**FAIL `printing` (open, the stuck-at-start issue from the PrusaLink entry).** The dialog that holds the print at start arrived over Connect:
- `dialog_id` 1518091718, `code` "13805";
- no title and no text;
- buttons Change / Ok / Abort.

Per the owner's rule, the e2e answers only the expected print-start dialog. It is recognised by its title or text naming filament or material, and anything else stops the run unanswered. This dialog carried only a code, so it was not answered. The run's cleanup cancelled Foreman's own job, and the printer was left idle, with no dialog and bed target 0.

The firmware sends some dialogs as a code only, so the Live tab would show bare buttons. Foreman needs the code's text from Prusa's error-code list before a person, or the e2e, can tell what is being confirmed.

What 13805 means is not confirmed: the buttons suggest a filament check at print start. The e2e should allow it by code once its meaning is confirmed.

**Script fixes made in this run.**
- `connect-mk4-emu.sh --stop-serve` used to delete the settings file. `e2e-sim.sh mk4-emu` needs that file for the printer's token, so the first pairing could not be used and the owner had to load a new file. `--stop-serve` now only stops serving, and a new `--delete-file` deletes the file.
- Its `pkill -f "http.server 8443"` also matched the calling shell; it is now anchored to the `python3 -m http.server` process.
- The e2e used to answer any dialog that had a Continue or Ok button. It now answers only the print-start dialog during the start wait. Any other dialog, such as the hotend fan warning the owner saw earlier, is reported with its code, text and buttons, and not answered. That warning did not appear in this run.

### Foreman Connect: full control of Prusa printers — 2026-12-05

This corrects the PrusaLink entry below ("no G-code console, jog, temperatures…"). That entry still holds for PrusaLink's local API. But Prusa's firmware also speaks a second protocol, to Prusa Connect, and the server end of it is configurable, so Foreman can be that server itself. The owner asked for Mainsail-style control of Prusa printers without Prusa Connect running anywhere.

**What Foreman serves.** The protocol comes from Prusa-Firmware-Buddy `src/connect/` (connect.cpp, planner.cpp, render.cpp, registrator.cpp, command.cpp):
- `POST /p/register` / `GET /p/register`: pairing by code.
- `POST /p/telemetry` and `POST /p/events`: HTTP-mode firmware, where commands come back in the POST answers.
- `GET /p/ws` with subprotocol `prusa-connect`: websocket firmware (MINI, MK3.5, MK4, XL, CORE One).
- The printer authenticates with its Connect token (`Token` header), not a Foreman login. The token is stored as a SHA-256 hash (migration 0027).

**What a paired printer gets** (`PrinterFeatures`):
- Raw G-code over Connect gives console, jog, home, motors off, extrude, and nozzle and bed targets. The commands are the ones the Marlin driver builds. Moves are refused while a print runs.
- `DIALOG_ACTION` answers the dialog on the printer's screen (title, text and buttons arrive in `STATE_CHANGED` events). This clears MK4-emu's stuck ATTENTION from the Live tab.
- Temperatures are pushed (about every second over the websocket) and override the 2 s PrusaLink poll.
- Print tracking, files, upload and start stay on PrusaLink, unchanged.

**Protocol limits Foreman follows:**
- One command at a time: a second one is `REJECTED` "Processing other command". Foreman queues per printer and waits for `FINISHED`, so quick jogs run in order instead of failing.
- A command is at most 512 bytes with its 9-byte header, so long G-code is split at line ends.
- `SET_VALUE` can't set temperatures; G-code (M104/M140) does.

**Pairing.** The printer's Connect hostname is read-only in its menu; only `prusa_printer_settings.ini` (`[service::connect]` hostname, port, tls, token) on its USB drive sets it, via Load Settings. So Settings → Printers → Foreman Connect saves that file with Foreman's LAN address (the local address of the route to the printer) and a fresh token. Pairing by code (Add Printer to Connect) works for a printer already pointed at Foreman. Plain HTTP only: no TLS (`tls = false`); Foreman's port is in the file.

**Checked** against a protocol mock written from the firmware source (core and router tests: websocket and HTTP mode, pairing, refusals, disconnects). In the real UI, a fake HTTP-mode printer stood in for MK4-emu: Move X+ arrived as `G91 / G1 X10 / G90`, and Continue on the dialog arrived as `DIALOG_ACTION`. **Not yet checked live on MK4-emu.** The settings file has to be put on the emulator's USB drive and loaded from its screen. PrusaLink's upload can't carry it: it takes printable files only (`415 Not a GCODE`, Buddy `gcode_upload.cpp`). `bash scripts/connect-mk4-emu.sh` shows the link state once that is done.

### Filament engine (doc 11 "Usage", "Uncertainty", "Rules", build order step 2) — 2026-12-12

Built in #71 without the simulators (they were down); run on them afterwards, 2026-12-12: `e2e-sim.sh` on Sim, OctoPrint-sim with and without the plugin, and Ender3-sim; `e2e-usage-sim.sh` (Moonraker link up, link down at the start, reporter forced to Foreman, live steps with a `kill -9` mid-print, enough filament in Send); `e2e-marlin-lost.sh` (connection lost mid-stream). `scripts/usage-check.sh` covers what needs no printer (below). Found and fixed there:

- **Double deduction when Moonraker's link was down at job start.** Moonraker keeps counting while disconnected and sends the backlog on reconnect (`spoolman.py`, `pending_reports`), so a print started just after a Foreman restart was deducted by both (Sim: 0.58 g for a 0.29 g print). A Moonraker pointed at this Foreman is now the reporter whether or not it is connected at that moment. If Moonraker itself restarts before it reconnects, its backlog is lost and that part is not deducted.
- **Send and the queue did not block on "not enough".** Only loading a spool did; a printer whose spool could not hold the job was still Ready, and the queue would have started it. New verdict `not_enough` (group fix: swap the spool, or queue).
- **Files that give only a length** (plain G-code headers) skipped the enough check; the length is now converted as it is for the deduction.
- **"Foreman (from the file)" with a linked Moonraker deducted twice** (Sim: 0.58 g for a 0.29 g print). Moonraker counts its active spool whatever Foreman's setting says, so Foreman now takes that spool away for the print and gives it back when the job ends (remembered in the database, so a restart mid-print doesn't lose it). If it can't be taken, Moonraker is the job's reporter. An OctoPrint-Spoolman plugin pointed at Foreman can't be silenced, so it stays the reporter even with this setting.
- **A stale job could stay "running" and take over the next print.** A driver that only publishes changes could say "idle" before the scheduler listened, and a running job was re-attached without looking at what was printing. Now an idle printer closes an open job on the next scheduler pass, and a different file, a lower progress, or a print time that can't fit closes it and opens a new one. Such a job ends as error with outcome unknown, unrated, and its filament runs from the last confirmed progress to all of it. The same print after a restart still re-attaches.
- **A range widened by Foreman's own deductions never asked for a reweigh**; only Moonraker's `/use` calls and reweighs were checked. Checked when a job is settled (not on live steps, or a dismissed item would return every percent).
- A Bambu on LAN no longer publishes "idle" before a report has named its state.

`bash scripts/e2e-all-sims.sh` runs all of these in sequence.

Follow-up, 2026-12-12:

- **Reservations, the shopping list, project needs and spool options count files that give only a length.** The length is weighed by the density and diameter of the spool's filament; with no spool picked yet, by the sliced material's usual density at 1.75 mm. The "enough filament" check uses the spool's filament too. The deduction itself still uses the material's usual density at 1.75 mm.
- **`PUT /api/jobs/{id}/duration`** `{"duration_secs": n | null}` corrects how long an ended job ran (`null` = unknown). Statistics and maintenance hours are summed from the jobs, so they follow at once. No UI for it yet.
- **A printer with no report yet shows "Connecting"**, not "Offline". The Bambu LAN driver logs the first state it was told on each connection; `scripts/startup-state-watch.sh <printer id>` records what the server says from its first answer on.

As built:

- **One reporter per job, stored at job start** (`decide_reporter`, `FilamentUsage`: host_live / foreman_stream / foreman_progress / end_only / none). It replaces `resolve_reporter` and `deduct_once`. A job never changes reporter.
- **Moonraker pointed at "another Spoolman" is detected with the `server.config` RPC** (`[spoolman] server`), because `server.spoolman.status` only says connected or not. Connected with an unknown URL is treated as Foreman, as before. Another URL means foreman_progress plus the Attention item "Point it at Foreman". OctoPrint's equivalent (`spoolman_elsewhere`) already existed.
- **Ledger** (migration 0028 `usage_ledger`): one idempotent row per deduction, unique key `job:<id>:tool:<n>:<kind>`; the `live` row is one cumulative row that only moves forward; the closing row (`reconcile`/`stop`/`measured`) is the correction against it, so rows sum to the final range. A `reweigh` row resets the range (rows since the latest reweigh). Spoolman and Foreman use separate SQLite files, so each row carries `applied_best` and pending rows are applied once, also after a restart (`recover`). Existing `done` job deductions were migrated as applied rows with min = max = best, so nothing is counted twice.
- **Unknown progress / connection lost:** the spec gives the range est×(last p … 1) only. The best estimate is the midpoint est×(p+1)/2. A "complete" the host guessed at ≥ 95 % last progress counts as finished.
- **Old expectation changed:** a guessed cancel at 50 % used to deduct 6.25 g (the lower end). It now deducts best 9.38 g, range 6.25–12.5 g, live step 6.25 g then +3.13 g.
- **"Not enough" is now a Block** when need > max (it was a Warn); min < need ≤ max is a Warn "Might not be enough - reweigh to be sure", overridable. Reservations, shopping list and project fit use the guaranteed minimum.
- **Prints started outside Foreman** record the job and deduct nothing until the owner answers "Which spool did this use, and roughly how much?" in Attention (`usage_attribute:<job>`, once per job).
- **Spoolman compatibility, checked with real requests against 7912** (`scripts/usage-check.sh`): `PUT /spool/{id}/use` (Moonraker, OctoPrint-Spoolman) lands as a `measured` row with a small error; `PATCH remaining_weight` and `PUT /measure` land as a `reweigh` row and reset the range; the range lives in the spool extra fields `remaining_min` / `remaining_max` (float, g), which Spoolman accepts and returns as JSON-encoded strings, and which are removed again when the range is 0. Two oddities, both harmless to Moonraker: the PATCH response carries the extras from before the reweigh (the hook runs after it is built; a GET is right), and a spool created with `remaining_weight` below the filament weight starts with that much already used.
- **Tracking Off** hides the usage-accuracy settings (nothing is counted).

### Bambu LAN control driver — 2026-12-07

Checked against OpenBambuAPI `mqtt.md` and the owner's A1 (firmware 01.04, `docs/test-printers.md`). Not yet run live on the printer: every item marked *live check* needs the owner's "A1 go".

- **Serial table was wrong.** `model_from_serial` guessed prefixes; the owner's printers show `039` = A1 and `01P` = P1S (read from the dev DB). The table is corrected and the mock test now calls the real function.
- **Capability by proof.** Control only when the firmware is below the Authorization Control cutoff (A-series 01.05.00.00, P-series 01.08.02.00, `bambu_control::lan_control`) or the owner ticks "LAN Developer Mode" (migration 0027). Firmware comes from `get_version` on every connect and is stored. Unknown firmware = watch-only. A P1S on 01.09 and an A1 on 01.07 come out watch-only (tests in `compat.rs`). The old cloud-mode reason strings were replaced by the reasons from this one function.
- **`bed_levelling` spelling.** The reference writes `bed_leveling` in one place and `bed_levelling` in another. `project_file` sends both keys. *Live check.*
- **`ams_mapping` format.** The reference shows an array indexed by filament, with the global slot (`ams*4+tray`) and `-1` for unused. The external holder is sent as 254 with `use_ams` false when it is the only source. The reference doesn't document the external-holder value; 254 follows Studio. *Live check.*
- **File URL.** docs/12 says `file:///sdcard/…`; the reference shows both `ftp://` and `file:///sdcard/`. Foreman uploads to `/foreman/` and sends `ftp:///foreman/<name>` with `param Metadata/plate_N.gcode`. *Live check.*
- **Writes only in `/foreman/`.** `BambuStorage` refuses any write or delete outside it; delete-dir, move and copy are refused. Names get a unique suffix.
- **Wrong model / plain G-code reuse `Unsupported`.** "Sliced for X, this printer is Y" and "Plain G-code isn't supported on Bambu printers yet" are verdict group Cannot, not a new verdict kind. `file_meta.bed_type` (migration 0027) is NULL for files parsed before this change until they are parsed again.
- **Queued prints use plate 1 and default options.** A queue item stores no plate or slots, so `SchedEnv::start` now takes the file id and matches the slots at start time. Plate pick and options exist for Send only.
- **HMS has no licensed text.** Bambu's HMS text isn't under a licence Foreman can ship, so an Attention item reads "Printer message <code>" with Bambu's code format and a link to their wiki. Foreman never answers a prompt on the printer. A cancel (`print_error` 0x0300400C) isn't raised.
- **Filament.** Each AMS slot keeps the identity the printer reports (`rfid` with `tray_uuid`, else `reported`). The remaining % is shown only for spools the AMS read by RFID; AMS Lite gives none. Usage is `foreman_progress` per tray through the mapping. No auto-assign. *Superseded by docs/11 step 3 (2026-12-12): a known `tray_uuid` assigns its spool (spool extra field `tray_uuid`); any other loaded slot asks in Attention, and nothing else is assigned without a tap.*
  - **Spools tab redesign (2026-12-12).** Finder beside the slot column (slots on top on a phone), click or drag to assign, one confirm for a mismatch or a move, Undo restores the printer slot, and a write during a print waits for it to end (dropped if the slot changed meanwhile).
  - **AMS write (owner's choice, 2026-12-12; the per-printer switch was removed the same day: "if it can, it should").** On every Bambu that allows control over LAN: assigning a spool to a slot in Foreman also sends `ams_filament_setting` (generic preset for the material, the spool's colour). Never for an RFID slot or a material without a generic preset; during a print it waits for the end. A spool that doesn't match the slot is loaded and written only after the owner confirms the exact change (added after the first live test wrote the wrong spool's colour unasked). The A1's AMS keeps the previous spool's settings after a swap, so this is what saves entering the colour twice. *Live check.*
- **Live on the A1 (2026-12-07, "A1 go"): SD card in the Library, `/foreman/` upload + delete.** Listing the SD root, upload into `/foreman/`, download back (identical), delete, and the rest of the root unchanged all pass (`scripts/bambu-a1-dummy.sh`). Found live: before the first send `/foreman/` doesn't exist and the card answers FTP `550` to a listing, which broke the first upload; a missing `/foreman/` now lists as empty. The folder now exists on the card. Delete of a bare name outside `/foreman/` does nothing (reported as not found).
- **Console is send-only.** The A1 doesn't answer `gcode_line` with text; the UI says so. Temperatures, jog, home, extrude and fans all go through `gcode_line` (fans as `M106 P1|2|3`); speed levels use `print_speed`, the light uses `ledctrl`. Emergency stop, babystep and macros are not implemented.
- **Camera.** TCP 6000 over TLS (80-byte login, then 16-byte header + JPEG). The server keeps one session per printer and fans frames out; the access code never reaches the browser. The wire format comes from ha-bambulab and the 2026-12 probe, not from OpenBambuAPI. LAN only. *Live check.*

### Camera set by hand — 2026-12-05

At the owner's request any printer can have its own camera URL (Settings → Printers → Camera, `printer.camera_url`, migration 0026). It is meant for PrusaLink and Marlin printers with an IP camera next to them. It wins over the cameras Moonraker or OctoPrint report. It takes an HTTP JPEG snapshot URL or an MJPEG stream; for a stream Foreman's snapshot endpoint returns its first frame, so the feed is the same 10 s refreshed picture as other printers. **RTSP is refused** with a hint: playing it needs a video decoder, and there is no Rust-only one (no ffmpeg at runtime, D-stack). Prusa's own Buddy3D camera may only offer RTSP locally; not checked, no hardware. A `user:password@` in the URL is masked in API answers like the PrusaLink password, and a masked URL sent back keeps the saved password. Checked live with HellV0's camera (read only).

### Marlin over TCP driver — 2026-12-05

Checked live against Ender3-sim (Marlin bugfix-2.1.x in the Marlin Simulator, `MACHINE_TYPE:Ender-3 (Simulated)`, 1 extruder).

**M115 capabilities.** `AUTOREPORT_TEMP:1` (so M155 S2, no M105 polling), `SDCARD:1` but `AUTOREPORT_SD_STATUS:0`, `EMERGENCY_PARSER:0`, `LONG_FILENAME:0`, `HOST_ACTION_COMMANDS:1` (it sends `//action:notification … Ready.`). `ok` carries ADVANCED_OK buffer counts (`ok P15 B3`); the link ignores them and keeps one numbered line in flight (ping-pong). That is simple and always correct, but slow on real serial bridges; good enough for the simulator and typical files.

**No SD card in the simulator.** `M21` answers `echo:No SD card` and `M20` answers `echo:No media`. SD mode (M23/M24, M27 bytes, M25/M524, M28 upload) is tested only against the protocol mock. Live, setup reports "SD card: none in: prints are streamed by Foreman".

**Line numbers.** Unnumbered lines are accepted. A bad sequence answers `Error:Line Number is not Last Line Number+1, Last Line: 0`, then `Resend: 1`, then `ok`. The link starts with `N0 M110 N0` and resends from the requested line.

**No emergency parser: cancel waits for heating.** M108/M410/M524 can't break into an M109/M190 wait, so a cancel during heat-up takes effect after the wait ends. The cancel G-code (heaters off, fan off, Z+10, home X Y, motors off) is queued next. In the e2e cancel step this arrived within the 270 s window.

**One TCP client at a time.** A new connection to the simulator closes the previous one (the last client wins), like most serial-to-TCP bridges. A first check looked like both stayed connected, but only because the first client got its answer before the second one connected. Two Foreman printers on one address knocked each other offline every second (seen live). So an address can now belong to one Marlin printer only: create and update refuse a second one with "already added as …". A link that drops within 30 s of connecting backs off (up to 15 s) instead of reconnecting every second. Setup's Test (M115) on an address Foreman already drives briefly takes the link; the driver reconnects.

**Real time.** The simulator heats at about 4 °C/s (nozzle) and 0.4 °C/s (bed), and moves at real speed. The e2e file `scripts/sim/Foreman_ender3_tiny.gcode` (175/40 °C, two 40 mm squares) runs in about 1.5 min. After the run Marlin's own `E:78.00` matched Foreman's count (80 mm extruded, net retractions, 2 mm final retract) exactly.

**Not checked live: a dropped link mid-stream.** The simulator can't be restarted from here. The mock covers it: the job ends failed at the last acked line, and heaters go off (M104 S0 / M140 S0 / M107) when the link comes back. Doc 11 step 2 plans a lost-connection case on Ender3-sim.

### PrusaLink driver — 2026-12-05

Checked live against MK4-emu (Prusa firmware 6.6.0+15528 in an emulator, PrusaLink API 2.0.0).

**The web page is always gzipped:** Prusa firmware serves `/` with `Content-Encoding: gzip` even when the client didn't ask for it. Without decoding, the probe and the native-UI check read binary and missed the `<title>PrusaLink</title>`. `compat::page_text` now inflates a gzip body (by its magic bytes) before the title check. The page has no `X-Frame-Options`, so the native UI is framed. The page loads without a login, and the browser asks for the Digest login when the UI calls the API.

**The login is Digest without `qop`:** the challenge is `Digest realm="Printer API", nonce="…", stale=false`, so the response is the RFC 2069 form, MD5(HA1:nonce:HA2). The client also speaks `qop=auth` and refreshes a stale nonce once, e.g. after a restart. On Prusa firmware the user is always `maker`. Setup stores a user anyway (new `printer.username`, migration 0024), since Prusa Link on a Raspberry Pi lets you choose one. The password goes in `access_code`, the API key in `api_key`.

**PrusaLink v1 gives no bed size, model name or tool count:** `/api/version` `printer` is a type code (`1.4.0` = MK4, per Prusa-Firmware-Buddy `printer_model_data.hpp`). The driver maps the code to a model and its published print area (`prusalink::model_facts`). Models whose bed isn't known (iX, CORE One L, INDX) report no bed. An MMU (`/api/v1/info` `mmu: true`) gives 5 filament slots. The v1 spec has no tool count for the XL: an XL shows 1 slot unless the status lists slots (`printer.slot.slots`, read when present). That part isn't checked on real XL firmware.

**What PrusaLink can't do:** the v1 API has no G-code, jog, temperature, fan or motor endpoints. Console, jog, motors, extruder and set-temps are therefore false, and the API only pauses, resumes and cancels (`/api/v1/job/{id}`). `/api/v1/cameras` answers 404 on the MK4, so the printer shows "No camera". Files have no move or copy.

**No push API:** status is polled every 2 s. Three failed polls in a row mark the printer offline. After that, polls back off up to 15 s, and the first answer re-reads the capabilities. A print gone without `FINISHED`/`STOPPED` (the printer restarted, or the screen was cleared between polls) ends as a guess, with the outcome recorded as `unknown`.

**Live capabilities from the driver manager:** the cached capabilities used to take the live bed, extruders and model only when the driver reported a bed size. PrusaLink reports its facts on the first answered poll, which can come after connect, and some models report no bed. The merge now keys on `firmware_version` and keeps known values when the live ones are missing.

**MK4-emu had no USB drive:** `/api/v1/storage` reported `available: false`, and every upload answered `507 Insufficient Storage`. Send needs the printer's USB drive, so the Test probe now shows "USB drive: none in" as a failed check. The owner was asked to attach a drive image to the emulator.

**USB uploads are stored under 8.3 names:** with the USB drive attached, `PUT /api/v1/files/usb/Foreman_mk4_tiny.gcode` answers `201` with the stored entry: `name` `FOREMA~2.GCO`, `refs.download` `/usb/FOREMA~2.GCO`, `display_name` the long name. Listings and `/api/v1/job` report the same pair. Foreman used to start the print with the name it sent. It now starts with the path from the upload's answer (`PrinterStorage::upload_to_print`, `prusalink_files::stored_path`; a lookup by the sent name if the answer has none) and shows `display_name` everywhere: Library listing, job file, Fleet status. Checked live: the print-now job started as `FOREMA~2.GCO` and Foreman showed `Foreman_mk4_tiny.gcode`.

**A new upload is "busy" for a while:** right after an upload, `DELETE` of that file answers `409 File is busy`, by 8.3 or long name, for more than 10 minutes. The printer's screen most likely holds the newest upload open on its print preview. Once other prints had been started and cancelled, that file deleted fine. Foreman reports the 409 as "printer busy or file in use".

**MK4-emu stops every print at the start (open, owner):** right after `POST` start, the printer goes to `ATTENTION` with the job `PAUSED` at 0 %. `status_printer` has no message, `/api/printer` shows `link_state: ATTENTION` and `material: "---"`, and `PUT /api/v1/job/{id}/resume` answers 409. Removing the file's `filament_type` header doesn't change it, so it's a dialog on the printer's own screen (likely no filament loaded) that PrusaLink v1 can't answer. Foreman shows the job as paused with "The printer needs attention (see its screen)". The e2e steps from `printing` on can't pass until someone answers the dialog on the emulator, or the emulator is set up with filament loaded. Asked the owner. Both stuck jobs were Foreman's own and were cancelled through the API.

**e2e cleanup left a stuck print-now job:** `e2e-sim.sh` only cancelled the queued job, and only while it was `printing`. It now also treats the print-now job as its own and cancels it when it is printing, paused or in `ATTENTION`. A run's `spool-unload: HTTP 000` came from a parallel `cargo check-all`: its `stop-server` step stopped the e2e server. Don't run the two at the same time.

**PrusaLink password in Settings:** Settings → Printers shows User, Password and API key fields for a PrusaLink printer. The password stays in `access_code` as before, but the API now only returns it masked (`••••` plus the last two characters, from `Printer::redacted`), and a masked value sent back keeps the stored one. A Bambu access code isn't masked, since it's shown on the printer's screen and the form saves it back. Test login uses whatever is filled in: user + password, else the API key, else the saved login (probe `printer_id`). Changing the login restarts the driver.

**#58 CI (fixed in its branch before merging):** the test helper `reset_to_pre_tracking` dropped 0023's table and columns unconditionally. On CI one of the columns wasn't there, and `ALTER TABLE … DROP COLUMN` failed with "no such column". Local runs never reproduced it. The helper now drops only what exists.

### OctoPrint driver — 2026-12-05

**OctoPrint's web UI can't open inside the Foreman popup:** OctoPrint sends `X-Frame-Options: sameorigin` (framing is off by default), so PR #53's iframe panel would show a blank page. Foreman now checks the framing headers when it probes the page (`NativeUi.frameable`). A page that can't be framed opens in its own decorated desktop window (`WebviewUrl::External`), or in a new browser tab in the web client. Klipper UIs are unchanged.

**OctoPrint doesn't report every print end:** after a cancel, it sometimes goes idle without a `PrintCancelled`/`PrintDone` event, or the event arrives late. The driver keeps the print running for 10 s after idle. If no end event comes, it guesses the end from progress and records the outcome as `unknown` (doc 11's outcome confidence). It doesn't record that guess as confirmed.

**OctoPrint analyses uploads only while idle (`gcodeAnalysis.runAt: idle`):** a file sent and printed straight away has no `/api/job` filament estimate during its own print. The job's per-tool `mm_estimate` therefore starts from the file's own header length. OctoPrint's estimate replaces it when it reports one (from `/api/job`, a `MetadataAnalysisFinished` event, or the file's analysis).

### Session 1 — 2026-11-08

**Broken rustup shim on dev machine (not a brief issue — environment note):**
`/usr/bin/cargo` and `/usr/bin/rustc` are symlinks to `/usr/bin/rustup`, which is a Pacman-managed shim that fails with `error: unknown proxy name: 'open_codesign'`. The actual working toolchain is at `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/`. All `cargo` commands in this session were run with the full path: `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo`.

**Fix for future sessions:** add `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin` to `$PATH` before the system path in `~/.config/fish/config.fish`. Suggested line:
```fish
fish_add_path --prepend ~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin
```
After that, `cargo` and `rustc` resolve to the working toolchain.

**ts-rs chrono feature not in scaffold brief:** `ts-rs` v10 requires the `chrono-impl` feature to derive `TS` for `DateTime<Utc>`. Added `chrono-impl` to `ts-rs` workspace dependency. Not a contradiction with upstream — just a dependency detail not mentioned in the doc.

### Session 4 — 2026-11-08

**`RUSTUP_TOOLCHAIN=stable` required for `cargo test`:** On this machine rustup attempts to auto-install old toolchain versions (1.57.0) during the build, which causes `--check-cfg` to be rejected. All `cargo` commands must be prefixed with `RUSTUP_TOOLCHAIN=stable` (or the full toolchain path) to prevent this.

**Migration SQL split strategy:** sqlx's `execute()` on SQLite only processes a single statement per call. Multi-statement migration SQL blocks must be split on `;` and executed one statement at a time. Implemented in `migrations.rs::apply_from`.

**`92793c8a937c` color_hex alpha migration is a no-op for SQLite:** Upstream uses an Alembic `batch_alter_table` to widen `color_hex` from 6 to 8 chars. SQLite does not enforce VARCHAR lengths, so the migration records the revision but runs no SQL. The column accepts 8-char values regardless.

**"Fresh DB openable by Python Spoolman" test deferred:** This requires a running Python Spoolman instance. Deferred to section 1.5 (compatibility gate), which already calls for running `tests_integration/` against a live instance.

**`AnyPool::connect` does not set SQLite `create_if_missing`:** Unlike `SqlitePool::connect_with(opts.create_if_missing(true))`, `AnyPool::connect(url)` opens SQLite in read-write-only mode (no create). `From<SqliteConnectOptions>` is not implemented for `AnyConnectOptions` in sqlx 0.8. Workaround: `std::fs::File::create` the SQLite file explicitly before calling `AnyPool::connect`, then run WAL/FK PRAGMA commands as the first query.

**SQLite error code 1 is generic:** `is_table_not_found` must not short-circuit on a non-nil error code — SQLite code 1 (`SQLITE_ERROR`) is used for many errors including "no such table". Logic changed to check Postgres/MySQL specific codes first, then always fall through to a message-prefix check.

### Session 7 — 2026-11-08

**`setting` table upsert requires engine-specific ON CONFLICT syntax:** SQLite and PostgreSQL support `ON CONFLICT(key) DO UPDATE SET …`; MySQL requires `ON DUPLICATE KEY UPDATE …`. Implemented two paths (`setting::set` / `setting::set_mysql`) and routed based on `Engine`.

**`archived` filter in spool find uses `s.archived = ?` with bind `"0"` string:** Because `WhereBuilder` stores all binds as `String`, the boolean filter passes `"0"` or `"1"` as strings. SQLite accepts this for integer comparisons (implicit cast), and Postgres/MySQL also coerce. No issue found, documented here for clarity.

**extra field `weight_from_length` formula:** Upstream uses `volume_mm3 = length * π * (d/2)²`; existing `length_from_weight` used `radius_cm = d/20`. Both are mathematically equivalent but expressed differently — verified they invert each other correctly.

### Session 8 — 2026-11-08

**`Option<WebSocketUpgrade>` does not satisfy Axum 0.8 `Handler` trait bounds:** Using `Option<WebSocketUpgrade>` as a handler argument fails because Axum 0.8's macro-generated `Handler` impls do not cover this combination. Fix: a custom `OptWs(pub Option<WebSocketUpgrade>)` extractor that explicitly implements `FromRequestParts<S>` by calling `WebSocketUpgrade::from_request_parts` and wrapping errors in `Ok(None)`. This avoids the blanket `Option<T>` impl issue entirely.

**`ApiError` lacked `From<std::io::Error>`:** The backup handler uses `tokio::fs::create_dir_all` and `tokio::fs::copy`, both of which return `std::io::Error`. `SpoolmanError::Io` already wraps it via `#[from]`, but `ApiError` only implemented `From<SpoolmanError>` and `From<serde_json::Error>`. Added `impl From<std::io::Error> for ApiError` to `api/error.rs`.

**`RUSTC` env var required when `cargo` is called via full toolchain path:** Even with `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo`, the subprocess `rustc` calls fall back to the system PATH where the broken shim lives. Setting `RUSTC=~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/rustc` explicitly prevents this.

**`db::search` takes `&Engine` but only uses it in `attach_filament_spools` (not yet):** The `_engine` parameter is prefixed as unused. Engine-specific SQL for the search path is deferred to session 10 (SQL LIKE filter optimisation).

**External DB (SpoolmanDB) download/cache deferred:** `api/external.rs` returns empty arrays. The external DB download, cache, and proxy logic is deferred to session 10 per the original plan.

### Session 10 — 2026-11-08

**Axum 0.8 `nest()` does not reliably match root route inside nested router:** `Router::new().nest("/api/v1", Router::new().route("/", get(ws_handler)))` returns 404 for `GET /api/v1/` in Axum 0.8. The fix is to register the root WebSocket route directly on the outer router: `.route("/api/v1/", get(ws_handler)).nest("/api/v1", inner_without_root)`. The behavior difference was detected by the route-list integration test.

**Route-list test needed body check to distinguish handler 404 from routing 404:** The in-process route test fires real HTTP requests with dummy entity IDs (e.g. `/filament/1`). Handlers return 404 JSON `{"message":"..."}` when the entity is not found; Axum's routing 404 returns an empty body. Test updated to check `body.contains("\"message\"")` before counting a 404 as a missing route.

### Session 6 — 2026-11-08

**`AnyPool` cannot decode SQLite DATETIME or BOOLEAN columns:** When reading rows via `AnyPool`, sqlx's Any driver fails with "Any driver does not support the SQLite type SqliteTypeInfo(Datetime/Bool)" even when `String`/`i64` are used in the struct and even with `try_get_unchecked`. Fix: `CAST(col AS TEXT)` for all datetime columns and `CAST(col AS INTEGER)` for boolean columns in every SELECT query that goes through AnyPool. The stored values are correct TEXT/INTEGER — only the type-affinity metadata confuses the Any driver.

**`AnyQueryResult::last_insert_id()` returns `None` for SQLite:** The Any driver's `last_insert_id()` does not populate for SQLite. Fix: use `INSERT ... RETURNING id` for SQLite (supported since SQLite 3.35.0, 2021-03-12) and Postgres; use a transaction + `SELECT LAST_INSERT_ID()` for MySQL only.

**Axum 0.8 uses `{id}` path syntax:** Axum 0.8 changed path parameters from `:id` to `{id}`. All route definitions updated.

**Ambiguous column in ORDER BY across JOINs:** Unqualified sort columns (e.g. `id`) in multi-table JOINs trigger "ambiguous column name". Fix: `qualify_sort()` helper maps bare column names to qualified names (e.g. `id` → `s.id`) before `order_by_sql()`.

**SQLite BOOLEAN NULL default for spool:** The `archived` column has no DEFAULT in the schema, so new spools without an explicit `archived` value are stored as NULL. The `archived = 0` filter then excludes them. Fix: default `archived` to `0` in the spool create function (matching upstream Spoolman's Python model default of `False`).

### Doc 07 §A (filament tracking optional) — 2026-11-18

**No "Colour" verdict exists.** Doc 07 lists Colour, Material and No spool as the verdicts Off drops. `compat::Verdict` has only `Material` and `NoSpool`; colour is a `FilamentMatch` level on the result, not a verdict. Off drops those two verdicts (`FilamentMode::policy().verdicts`) and reports `FilamentMatch::Unknown` for every file.

**No "profile match levels" in the engine.** The compat engine has no slicer-profile match levels to keep. The only match levels are `FilamentMatch`, which are spool and tray based and are always `Unknown` in Off.

**No spool Attention items exist yet.** There is no runout-to-load-spool or low-spool Attention kind to switch off; "paused" and "error" come from the printer and are unchanged.

**External = Full after the import.** External tracks spools exactly as Full; the one-time import is the existing Setup → Filament data flow. Its Spoolman API default is on, as in Full.

**Spoolman API switch on a mode change.** The switch defaults to the mode (on in Full/External, off in Off) only while it has never been set. The first mode change pins it to its current value, so an existing install that turns tracking Off keeps answering on 7912 (doc 07: "silently dropping that is worse"), and the confirm text says so. The setup wizard's "No filament tracking" choice sets Off with the API off, since nothing points at a fresh install yet. The listener now starts and stops live (`Tracking::serve_api`), not only at startup.

**Settings → Filament names Spoolman.** With tracking Off, the only UI text that mentions Spoolman is the Settings → Filament section itself (the Full/External descriptions and the API switch).

### Doc 07 §B session 3 (Bambu Cloud transport, monitoring only) — 2026-11-18

**MQTT username is not in the token.** The brief says `u_<uid>` where uid is the `preferred_username` claim of the access-token JWT. Both real accounts' tokens are opaque (one segment, not a JWT), as OpenBambuAPI `cloud-http.md` also notes ("no longer provided within access tokens"). The uid comes from `GET /v1/user-service/my/profile` (`uid`), fetched once per account connection; a JWT `preferred_username` is still used first when a token is one. Verified: `u_<profile uid>` + token → CONNACK Success on `us.mqtt.bambulab.com:8883` for both accounts.

**Print history is `/v1/user-service/my/tasks`, not `/v1/iot-service/api/user/print`.** `/user/print` returns each bound printer's *current* state (`dev_id`, `dev_name`, `dev_online`, `dev_access_code`, task fields null when idle); it holds no history. History is `GET /v1/user-service/my/tasks?deviceId=<serial>&limit=N` (`hits[]`: `id`, `title`, `status` 2 finished / 3 failed-or-cancelled, `startTime`, `endTime`, `weight`, …). The printer page shows that, read-only. `/user/print` is used once when a device becomes a new printer, for its LAN access code.

**No `pushall` over cloud means state can be unknown.** P1/A1 send deltas; the full state comes from `pushall` on `device/<serial>/request`, which this session must not publish. Observed with no request sent: all three printers pushed a full report (with `gcode_state`) on their own within 91–261 s; until then only temperatures/Wi-Fi arrive. The cloud path withholds status until `gcode_state` is known, or takes it from the printer's last LAN status (seed), so an unknown state can never close a running job. A freshly linked cloud-only printer shows no status for up to a few minutes.

**`print_status` in `/user/bind` is not the printer state.** The A1 reported `ACTIVE` there while idle (MQTT `gcode_state: FAILED`, LAN idle). Not used.

**rumqttc's 5 s connect timeout was too short.** The A1 on Wi-Fi answers ping in ~2 s; TCP + TLS + CONNACK hit the default timeout ("Network timeout") on both LAN and cloud in the debug build. LAN and cloud now allow 20 s (`CONNECT_TIMEOUT`). The LAN driver's own 10 s handshake deadline never applied before, since rumqttc gave up at 5 s.

**Bambu over LAN stays "Not supported (cloud mode)".** Compat now decides by the active path (`compat::Reach`, `control_refusal`): cloud path → new verdict `cloud_only` ("Cloud only: watch, can't send"); Bambu on a LAN path keeps `unsupported` (no signed / Developer-Mode dispatch exists yet). `cloud_only` is in the verdict set of every filament mode. It is transient, so queueing to that printer is still allowed; Print now, Start next and printer commands are refused.

**Migration numbering.** #33 (`0018_job_open_unique`) and #34 (`0018_bambu_account`) both used 0018; on this branch the account table is 0019 and the token-rejected column is 0020. Migrations run every statement idempotently on each start, so a database that already ran #34 is unaffected.

**Cloud `pushall` (branch `cloud-pushall`, owner instruction 2026-11-19).** Supersedes the "must not publish" note above: the cloud transport may publish exactly one message, `pushall`, to `device/<serial>/request`. It goes out once when a printer's cloud path comes up and at most once per 5 minutes per printer after that (floor held in `CloudHub`, so path flaps cannot reset it). It is the only publish in `bambu_cloud.rs` (`pushall::send` takes only a serial); a unit test counts the publish calls. The control ban stands: no dispatch, upload or camera over cloud.

### Session — 2026-11-30 (Calistar model catalogue, docs/08 item 1)

- **"Send the selected star through the existing print path" can't send the STL itself:** Foreman doesn't slice (docs/08), and an STL is not printable. Before this session `/api/send` did not refuse STL (compat passed it, so print_now would have uploaded the STL and started it); it now refuses STL with 422 "slice it first", same rule as transfers. "Print this star" sends a *sliced* copy of the chosen star (Library `Calibration/` or `Slicer inbox/`, name starting with `calistar_{w}x{p}`) through the normal `/api/send` print_now, after the normal compat check. With none, the page offers "Put the STL in the Library" and says to slice it for that printer.
- **Calistar footprint is nominal width + 8 mm** (e.g. `calistar_120x3` = 128 × 128 × 4 mm).
- Upstream's Calitower Z files are not bundled (docs/08: no Z). Vendored files are unmodified (`crates/foreman-core/assets/calistar/`, commit in `NOTICE.md`, credit in `THIRD_PARTY_NOTICES.md`).
- **Owner, same day:** measuring must not depend on printing. docs/08 items 2 and 3 were pulled into this PR: the Calistar page (size · printer · filament, optional print, measure panel sized to the point count, live results) with the worksheet maths ported to `frontend/src/calibration/calistarMath.ts`, and both applies wired to the existing endpoints (skew → `measurements` + `apply`, Klipper only and idle; shrinkage → `shrinkage/{filament}`).
- **Worksheet `computeTotalLength` divides by every nominal in a group,** even rows left empty, so a skipped row biases the skew. The port divides by the nominals of rows that have readings. Otherwise formulas are verbatim (`calculateDimensionality`, `calculateSkew` incl. its σ, `updateSkewKlipper` incl. the correction active while printing).
- **Shrinkage does not stack with a value already on the filament:** the existing save computes `100 / (1 + err)` from the readings alone (session 32). The page warns to measure a star sliced without the old value.

### Session — 2026-11-30 (Calibration UI rework, docs/08 measure interaction + filament picker)

- **Diagram targets sit on the worksheet's own labels.** The bundled `meas_pts_{m}.svg` files have no per-distance ids, so each target's position is the centre of its printed label, measured once by rendering the SVGs in Chromium (`frontend/src/calibration/calistarPoints.ts`). Outer/inner is read from the drawing: X outer labels are in the lower row, X inner in the upper; Y outer in the left column, Y inner in the right. The target sits on the upper/right copy; the label at the other end of the span gets a ring when that distance is active.
- **Filament picker data:** `/api/calibration/shrinkage` has no colour layout or grams, so the page also reads `/api/filaments` and joins by id for `colour_kind` and `grams_left` (no backend change). Colours are the same `colours` list (multi_color_hexes, else color_hex).
- **Phone "stepped list":** below 760 px the diagram is a small sticky overview (dots, no labels) and the slot steps through the distances with Prev/Next; the List toggle is still there.
- Maths and both applies unchanged (`calistarMath.ts`, apply handlers moved into the rail as-is).

### Swatch overview — 2026-12-01

**The swatch generator does not send prints.** The brief said "when the swatch generator sends a print, the job carries which filament the swatch is for". Tools → Swatches only downloads STLs (they need slicing), so there is no send to attach a filament to. Instead the STL name carries it (`swatch-fil<id>-….stl`; slicers keep it in the sliced file's name), and `job.swatch_filament_id` is read from the file name when the job opens. A renamed file, or a plate named after another model, marks nothing; mark those by hand.

**`swatch` already meant "printed".** The Foreman default extra field `swatch` (boolean, "Has printed swatch", also used by the old app) is reused as the flag; no `swatch_printed` field was added. The date is a new datetime field `swatch_printed_at`.

**Several swatches on a plate (2026-12-13).** A sliced file is named after one object only, so when a job ends `complete` the Library file's object labels are read too (`EXCLUDE_OBJECT_DEFINE`, `; printing object`, `M486 A`, `;MESH:`, `slice_info.config` objects) and every `swatch-fil<id>` on the plate is marked. Not covered: a slicer with object labels off, a print started on the printer itself (no Library file) and a 3MF with several sliced plates still go by the file name; an object skipped during the print is still marked.

**Migration renumbered on rebase (2026-12-02).** The swatch column was `0018_swatch_job` on its branch; main already had 0018–0020, so it is `0021_swatch_job`. A database that ran the branch's 0018 already has the column: the runner skips the "duplicate column" error and `user_version` moves to the new `SCHEMA_VERSION`.

### Native printer UI window — 2026-12-05

**Doc 02 said "Native UI = link out (new window / Tauri window)".** The link was a `target="_blank"` anchor, which the desktop webview drops (nothing opened, nothing logged), and for a printer added by its Moonraker port it pointed at Moonraker (`:7125`), not Mainsail. At the owner's request it is now: desktop, one frameless Foreman window per printer (thin bar from the window-chrome module + iframe of the web UI, size remembered in `native-ui.json`); browser, an in-app panel per printer (drag, resize, double-click maximize, place remembered in localStorage). The server decides it: capability `native_ui` (Klipper over LAN where a Mainsail/Fluidd page answers on the connection host; port 7125 maps to 80) plus `native_ui {kind, url}` on the printer list. Bambu never has one.

**No relay.** Neither Mainsail (HellV0, Sim) sends X-Frame-Options or CSP frame-ancestors, the clients reach the printers, and a release-style build (`tauri build --debug --no-bundle`, page on `tauri://`) frames `http://` LAN pages and fetches them without mixed-content blocking. So the window loads the printer's URL directly. A client that can't reach the printer (remote over a tunnel, or an https-served browser page) would need the relay; not built.

**DMA-BUF renderer back on (Linux).** The desktop binary used to force `WEBKIT_DISABLE_DMABUF_RENDERER=1` (an NVIDIA explicit-sync hang workaround). With it, Mainsail in the window stuttered badly (every frame a CPU copy); with it off the owner saw smooth popups on NVIDIA 620 + WebKitGTK 2.54 + KDE Wayland and no hang. The default is now on; README says how to turn it off where it still hangs.
