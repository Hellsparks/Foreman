# CLAUDE.md — Foreman

## Read before any feature work

1. Read `docs/01-workflows-and-backend-map.md` — architecture decisions (D1–D10), all workflows (W1–W15), Rust module map, build order.
2. Read `docs/02-interaction-map.md` — UI decisions (all locked), surface rules, backend implications.
3. Read `docs/03-ui-design-brief.md` — visual rules, shell layout, shared components, screen batches.
4. Read `docs/04-claude-code-phase0-1-scaffold-spoolman.md` — the task list. Tick boxes and commit after each session. Log any brief-vs-upstream corrections at the bottom.

Decisions in those docs are final. If something is impossible or contradicts upstream source (Spoolman, Moonraker, etc.), write it in the **Corrections log** at the bottom of doc 04 and tell the user. Do not re-open closed decisions.

---

## Rules

### Session start
At the start of every session, run gh pr list. If any PR other than this session's is open, list them and ask the owner whether to merge before starting. Main must never fall behind checked work.

### Language split
- **Backend:** Rust only. No Python, no Node.js at runtime.
  - **One exception (owner, 2026-11-10, D11):** `crates/foreman-bambu-helper/` may contain one C++ glue file (built by the `cc` crate) that loads Bambu's prebuilt network plugin, the way OrcaSlicer does. All logic stays in Rust; no other crate links C++. See doc 05 Phase 2C.
- **Frontend:** Vite + React + TypeScript. Styled exclusively from Fieldwork (`frontend/src/design/tokens.css` / `frontend/src/design/DESIGN.md`). No Tailwind, no other UI kit, no hardcoded hex.

### Fieldwork design system
- `frontend/src/design/DESIGN.md` — the authority for all UI decisions.
- `frontend/src/design/tokens.css` — only source of CSS variables (`--fw-*`). Never hardcode hex or other values.
- `frontend/src/design/AGENTS.md` — agent-specific guidance for the design system.
- Do **not** modify these three files; they are copied unmodified from `Hellsparks/Fieldwork-designtemplate`.
- Support all 4 schemes (fieldwork / vector / foundry / olive) × light/dark via `data-fw-theme` / `data-fw-mode` on `<html>`.
- No per-printer custom themes (Mainsail CSS scraping removed per D6).

### Window chrome
Window chrome (frontend/src/shell/window/ and the window capability permissions) is protected. Don't modify it unless the task is about window chrome. If a layout change makes the window-chrome tests fail, fix the layout, not the tests.

(Guard: `frontend/src/shell/window/windowChrome.test.tsx`, run by `cargo check-all` as the `window-chrome` step. Permissions live in `crates/foreman-desktop/capabilities/default.json`.)

### Commits
- Run `cargo check-all` before every commit (`scripts/dev-check.sh`: stops the server, fmt, clippy -D warnings, cargo test, frontend type-check + build + tests, rebuilds and starts the server, checks `/api/health` commit == HEAD, stops it; `--printers` adds read-only HellV0 checks, `--keep` leaves the server running).
- Use `cargo check-all` instead of running fmt/clippy/test/build separately. Read `.dev-logs/<step>.log` only for steps that failed.
- Small commits — one checkbox (or a cluster) per commit.

### Adding a migration (Foreman DB)
- Migrations live in `crates/foreman-core/src/db.rs` → `MIGRATIONS` and run exactly once, tracked in `schema_migrations`.
- Next id: one past the highest file in `crates/foreman-core/migrations/` (e.g. `0022_name`). Write `migrations/0022_name.sql` and append `Migration { id: "0022_name", sql: include_str!("../migrations/0022_name.sql") }`.
- One migration per PR. Never edit, reorder or remove one that has been merged; fix mistakes with a new migration. `LEGACY` (0002–0021) is frozen.
- Data migrations (UPDATE backfills, renames, table rebuilds) are fine now. Each runs in a transaction with its record; if it fails, it rolls back and the server refuses to start, naming the migration.
- `user_version` (= `SCHEMA_VERSION`, used by backup restore's "newer build" check) follows automatically and is never lowered. Don't touch Spoolman's `alembic_version`.

### Code quality
- No `unwrap()` / `expect()` in server code paths. Errors via `thiserror`; logs via `tracing`.
- Errors propagate as `AppError` from `foreman-core`.

### Secrets
- Never write a signing key password (or any secret) to a file on disk. Passwords go to the owner's password manager and GitHub secrets only.

### Claude Code settings
- Never edit Claude Code settings - not ~/.claude/ and not the repo's .claude/. If a permission or setting gets in the way, tell the owner instead.

### Shell compatibility
- Dev machine: CachyOS, fish shell, Wayland, NVIDIA. Second machine: Windows 11.
- Every command in docs and README must work in **fish** and on Windows.
- Use `cargo` aliases and `npm` scripts — no bash-only scripts, no `export VAR=…`.

### Reference repos (read-only, in `vendor/`)
- `vendor/foreman-overview/` — old Node app. Read for behaviour only; never copy its structure.
- `vendor/fieldwork-designtemplate/` — design system source.
- `vendor/spoolman-upstream/` — Spoolman v0.27.1 reference implementation.
- `vendor/` is gitignored and not committed. Cloned locally for reference.

---

## Tooling

rust-analyzer (LSP) is installed on this machine. Prefer it for symbol navigation,
go-to-definition, find-references and type lookup instead of grepping the tree - it
gives accurate types, which matters for the sqlx query structs and ts-rs bindings.
Use it to check a type or caller before editing rather than a full cargo build.

---

## Project layout

```
Cargo.toml                  workspace (4 crates)
crates/
  foreman-core/             domain types, AppError, event bus types
  spoolman-rs/              Spoolman-compatible API (Phase 1)
  foreman-server/           axum server: REST, /ws/events, static frontend
  foreman-desktop/          Tauri 2 shell (session 3+)
  foreman-bambu-helper/     (planned, Phase 2C) one process per Bambu account; Rust + C++ glue to Bambu's plugin
frontend/                   Vite + React + TS
  src/design/               DESIGN.md, tokens.css, AGENTS.md (do not edit)
  src/api/types/            generated by ts-rs (do not edit)
docs/                       design docs 01–04
vendor/                     gitignored reference clones
.cargo/config.toml          cargo aliases
.github/workflows/ci.yml    CI
```

---

## Dev quick-start (fish shell)

```fish
# Start the headless server (port 9090 by default)
cargo server

# Check everything before committing
cargo check-all

# Generate TypeScript types from Rust DTOs
cargo gen-types
```

---

## Spoolman compatibility (Phase 1, sessions 4–10)

Target: `Donkie/Spoolman` tag **v0.27.1**.

Contract sources in authority order:
1. `vendor/spoolman-upstream/spoolman/api/v1/*.py` — routes, params, filters, pagination
2. `vendor/spoolman-upstream/spoolman/database/*.py` — queries + weight logic
3. `vendor/spoolman-upstream/spoolman/ws.py` — WebSocket subscription tree + event shape
4. `vendor/spoolman-upstream/migrations/versions/*.py` — schema
5. `vendor/spoolman-upstream/spoolman/env.py` — env vars
6. `vendor/spoolman-upstream/tests_integration/` — integration test oracle

If brief disagrees with upstream source, **upstream wins**. Log the correction in doc 04.

---

## Running things yourself

- You start, restart and stop the dev server yourself. Never ask the owner to do it.
- Before any test that needs the server: kill whatever is on the port, rebuild, start the new binary in the background with output to a log file, wait until `/api/health` answers, then test. Same for the frontend dev server.
- Before starting the server or desktop app, list running vite, foreman-server and foreman-desktop processes and stop any that aren't running from this repo's folder. When a session ends, don't leave dev servers running from scratch or worktree copies. (A Vite left running from an old scratch copy once served the desktop app an outdated UI, and the owner thought finished work had been lost.)
- Launch the desktop app in dev mode from `crates/foreman-desktop/` with `../../frontend/node_modules/.bin/tauri dev` (Windows: `..\..\frontend\node_modules\.bin\tauri dev`). It starts Vite from `frontend/` on :5173 and loads the UI from there. `cargo tauri-dev` does not work here: the `cargo tauri` subcommand (tauri-cli) is not installed.
- Never start a shell command with `cd`, whether followed by `&&` or `;`. The shell already starts in the repo root: use relative paths (or `git -C <dir>`, `npm --prefix <dir>`), and keep the number of shell calls low.
- Don't read or search files with shell `grep`/`sed`/`head`/`cat`: use the built-in Read and Grep tools, which don't trigger permission prompts. Use Bash only for things that must actually run: cargo, npm, git, gh, starting servers.
- Edit files with the Edit/Write tools, never with python/sed/heredoc scripts.
- Keep scratch files inside the repo in `.dev-logs/scratch/` (gitignored), never in `/tmp` or anywhere else outside the repo: paths outside it trigger permission prompts.
- Multi-step checks (start server, poll, query, stop) go in a script under `scripts/`, run as one command. Don't write long one-liners with shell variables and loops: the permission checker can't analyze them and asks every time.
- After changing Rust code, always restart the server before testing. A stale binary has wasted two sessions already.
- The server logs its commit and build time at startup (`foreman-server starting … commit=… built_at=…`) and `/api/health` returns `{commit, built_at}`; check the commit matches HEAD (`cargo check-all` does this).
- To call protected routes locally, get a token with `cargo server -- dev-token` (or `target/debug/foreman-server dev-token`): a 30-minute admin session, token only on stdout. Send it as `Authorization: Bearer <token>`. **Never hand-edit the database to authenticate.**
- Never start a real print to test Send. Use `POST /api/send` with `"dry_run": true`: it runs compat and the upload, then stops before the start command.
- Only ask the owner to do something physical: touch a printer, clear a plate, press Print now on real hardware, or plug something in.
- Don't narrate what you're about to do and then stop. Carry the task through to the end, then report.
- Never ask a question the owner can't answer physically. Starting servers, rebuilding, choosing a branch name, picking a crate — decide it yourself and say what you chose.
- Never use `tail -N` on test or build output; it hides results. Use `grep -E "test result|FAILED|panicked|^error"`.
- When reporting, give evidence: the command's real output, not a description of it.
- If stuck after 3 attempts, stop and paste the actual error. Don't retry past that.
