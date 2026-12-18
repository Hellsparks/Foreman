# CLAUDE.md — Foreman

## Hard rules
- Session start: `gh pr list`; if a PR other than this session's is open, list it and ask whether to merge first.
- "merge #N" means merge once ALL CI jobs on that PR are green. If any are still running, wait. If any fail, stop and report - never merge red or pending.
- Never start a shell command with `cd`; the shell starts in the repo root (use `git -C`, `npm --prefix`).
- Read/Grep tools to read and search, Edit/Write to edit (no python/sed/heredoc); Bash only for what must run (cargo, npm, git, gh, servers).
- Scratch files go in `.dev-logs/scratch/` only, never `/tmp` or elsewhere outside the repo.
- Multi-step runs (start, poll, query, stop) are a script in `scripts/`, run as one command; no long shell one-liners.
- Before starting a server or the desktop app, stop vite/foreman-server/foreman-desktop processes not running from this repo; leave none running at session end.
- Never edit Claude Code settings (`~/.claude/`, repo `.claude/`); if one gets in the way, tell the owner.
- Never write a secret (e.g. signing key password) to a file; secrets go to the password manager and GitHub secrets only.
- Window chrome (`frontend/src/shell/window/`, `crates/foreman-desktop/capabilities/default.json`) is protected; if its tests fail after a layout change, fix the layout.
- Builds run niced (`nice -n 19 ionice -c3`) with the limits in `.cargo/config.toml`. Never run two builds/check-alls at once. Never raise these limits. (Scripts already do this via `scripts/lib-nice.sh`; for a bare `cargo`/`npm` run, prefix it yourself.)
- Never chain edit/format/commit in one command. Run the commit as its own step only after the previous step succeeded.
- Max 3 attempts per failure, then stop and paste the actual error.
- Never control the owner's mouse, keyboard or screen (xdotool, ydotool, input injection, screen automation). Test through headless browsers, the app's inspector or test hooks only.
- Simulators are free to play with (start, cancel, reset, clear errors) as long as nothing else is interrupted: if another session's print is running on one, wait for it. Details in docs/test-printers.md.

## Docs (decisions are final)
- Read before feature work: `docs/01` (architecture D1–D10, workflows, build order), `docs/02` (UI decisions), `docs/03` (UI design brief), `docs/04` (task list: tick boxes, commit per session).
- If a decision is impossible or contradicts upstream, log it in doc 04's Corrections log and tell the owner; don't reopen decisions.

## Stack
- Backend: Rust only, no Python/Node at runtime. Exception (D11): one C++ glue file in `crates/foreman-bambu-helper/` (via `cc`); see doc 05 Phase 2C.
- Frontend: Vite + React + TS, styled only from Fieldwork: no Tailwind, no other UI kit, no hardcoded hex.
- Form controls only from `frontend/src/ui/` (Select, Checkbox, Radio, Range, `.ui-input`); never a raw `<select>`, checkbox, radio or range. `src/ui/controls.guard.test.ts` enforces it.
- `frontend/src/design/{DESIGN.md,tokens.css,AGENTS.md}`: the design authority, `--fw-*` variables only; never modify (copied from `Hellsparks/Fieldwork-designtemplate`).
- Support 4 schemes (fieldwork/vector/foundry/olive) × light/dark via `data-fw-theme`/`data-fw-mode` on `<html>`; no per-printer themes.
- Server code: no `unwrap()`/`expect()`; errors via `thiserror` as `AppError` (foreman-core); logs via `tracing`.

## Commits
- `cargo check-all` before every commit (`scripts/dev-check.sh`; `--printers` adds read-only HellV0 checks, `--keep` leaves the server up). Read `.dev-logs/<step>.log` only for failed steps.
- Small commits: one checkbox or cluster each.

## Migrations (Foreman DB)
- In `crates/foreman-core/src/db.rs` → `MIGRATIONS`, tracked in `schema_migrations`; next id = highest file in `crates/foreman-core/migrations/` + 1.
- Add `migrations/00NN_name.sql` + `Migration { id: "00NN_name", sql: include_str!("../migrations/00NN_name.sql") }`.
- One per PR; never edit/reorder/remove a merged one; `LEGACY` (0002–0021) is frozen. Data migrations are fine (each runs in a transaction).
- `user_version` follows automatically, never lowered; don't touch Spoolman's `alembic_version`.

## Machines and shell
- Dev: CachyOS, fish, Wayland, NVIDIA. Second: Windows 11. Printers: Sim (test), HellV0, the P1Ss (real, read-only) and the A1 (real; actions only on "A1 go").
- Commands in docs/README must work in fish and on Windows: cargo aliases and npm scripts, no bash-only scripts, no `export VAR=…`.
- rust-analyzer (LSP) is installed: prefer it for types, definitions and references.

## Test hardware
- Simulators on 10.0.0.11 (docs/test-printers.md) are free to use as long as nothing else is interrupted (stale errors may be cleared). HellV0 and the P1Ss stay read-only. The A1 may run real actions only after the owner writes "A1 go" (one go = one test, plate clear).
- Their logins live only in `test-printers.local.toml` (gitignored); `bash scripts/test-printers-probe.sh` checks them read-only.

## Testing
- Testing is automatic and runs against Sim (Klipper simulator, 10.0.0.11). Sessions run print flows on Sim themselves - send, progress, finish, plate cleared, start next, cancel - and verify with assertions and screenshots, never by asking the owner to check.
- Every session that touches printing, the queue, jobs or Fleet runs `bash scripts/e2e-sim.sh` (about 5 min, not in check-all) and reports its PASS/FAIL lines. It needs `[spoolman]` on Sim (`bash scripts/sim-enable-spoolman.sh`, once).
- Ask the owner only about real hardware (HellV0 and the P1Ss stay read-only; the A1 needs "A1 go") and how a desktop window feels to drag/resize on KDE Wayland.
- Sim's SSH login lives only in `test-printers.local.toml` (gitignored) under `[sim]`; never in code, commits or logs.

## Layout
- `crates/`: `foreman-core` (domain, AppError, events), `spoolman-rs` (Spoolman API), `foreman-server` (axum REST, `/ws/events`, static frontend), `foreman-desktop` (Tauri 2), `foreman-bambu-helper` (planned).
- `frontend/src/api/types/`: generated by ts-rs (`cargo gen-types`), don't edit.
- `vendor/` (gitignored, read-only): `foreman-overview/` (old Node app, behaviour only), `fieldwork-designtemplate/`, `spoolman-upstream/` (v0.27.1).
- `.cargo/config.toml`: cargo aliases. `.github/workflows/ci.yml`: CI.

## Spoolman compatibility
- Target `Donkie/Spoolman` v0.27.1; upstream wins over the brief (log it in doc 04).
- Authority order in `vendor/spoolman-upstream/`: `spoolman/api/v1/*.py`, `spoolman/database/*.py`, `spoolman/ws.py`, `migrations/versions/*.py`, `spoolman/env.py`, `tests_integration/`.

## Running things
- `cargo server` (port 9090). Start, restart and stop servers yourself; restart after any Rust change.
- Before server tests: free the port, rebuild, start in the background with a log, wait for `/api/health`; its `commit` must match HEAD.
- Desktop dev: from `crates/foreman-desktop/` run `../../frontend/node_modules/.bin/tauri dev` (Windows: `..\..\frontend\node_modules\.bin\tauri dev`); `cargo tauri-dev` doesn't work.
- Auth token: `cargo server -- dev-token` (30 min admin, `Authorization: Bearer <token>`); never hand-edit the DB.
- On HellV0 and the P1Ss test Send only with `POST /api/send` and `"dry_run": true`; never start a real print there. On the A1 a real start needs "A1 go" from the owner (one go = one test).
- Only ask the owner for physical actions; decide everything else and say what you chose.
- Finish the task before reporting; report with real command output.
- Never `tail -N` build/test output; use `grep -E "test result|FAILED|panicked|^error"`.
