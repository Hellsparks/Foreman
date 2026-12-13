# UI overhaul plan (from the 2026-12-02 audit, main @ e6ee06c)

Source: 250 Playwright screenshots of every page/tab at 1920×1080 and 390×844, real data.
This doc is the driving plan: each phase below is one or a few Claude Code sessions.
Big layout changes get mocked in the design artifact first; bug fixes don't.

---

## What the audit shows

### 1. Real bugs (not taste)
- **Send panel ignores its own verdicts.** "Print now" shows on `bambu` ("Not supported
  (cloud mode)") and both cloud-only P1S. Printer names are blank on 3 of 4 rows; reasons
  are truncated ("Cloud only: watch, c…").
- **Printer Live isn't capability-aware.** Bambu printers (LAN and cloud-only) show
  Console, Macros, the Klipper jog pad, ΔZ babystep, Motors off and the extruder panel.
  A cloud-only printer is watch-only and should show none of those.
- **Webcams:** HellV0 shows a black frame (Fleet card and Live); Bambu snapshots return
  404 (`/api/printers/{4,5,6}/snapshot`) so their cards say NO SIGNAL.
- **HellV0 Files tab** sat at "connecting…" in the shot. Check whether it ever loads.
- **Phone: the edge-panel tab (›)** sits over list content mid-screen on most pages (two
  on Library).

### 2. Dead space (desktop)
Almost every page uses the top quarter of a 1920 screen and leaves the rest empty: Fleet
(4 small cards, then nothing), printer Queue/Files/Spools tabs, Jobs queue lanes (tall
empty columns), Templates (one row in a full-height panel), Attention (one line in a
full-height panel), Service (per-printer columns with one line each), Start print (a bare
file tree). Filament and Jobs History are the only pages that fill their width with
something useful.

### 3. Workflows are split across entry points
- **"Print something"** has three doors that look and behave differently: the top-bar
  Send button (Library inspector side panel), the phone "Start print" tab, and the
  `/start` page (a bare file tree). The send step itself is crammed into the bottom of the
  file inspector.
- **"What needs me"** is split between Fleet cards, the bell, the Attention page and the
  Jobs queue ("Plate cleared" lives only on the queue board).
- **Spool load/swap** lives on the printer Spools tab, a Fleet card menu item and the
  Filament pages, each with a different picker.

### 4. Inconsistency
Page headers differ (Settings has a kicker, Filament has a stats line, Fleet a count, Jobs
a stats line + big button); filter bars differ per page (Jobs History and printer History
are near-duplicates built differently); empty states differ; Settings is one long
multi-column masonry that's hard to scan.

---

## Principles for every phase
1. **Fill the page.** Content areas grow with the window; empty space gets a purpose
   (context panel, recent activity) or the layout collapses to fit. No full-height empty
   panels.
2. **Capabilities decide UI.** A control appears only if the printer's driver and active
   connection path support it. Same rule as compat verdicts: decided in one place.
3. **One way to do each job.** One Send flow, one spool picker (the shared
   FilamentPicker), one filter bar, one empty-state, one page header.
4. **Phone is designed, not squeezed.** Every page gets a deliberate 390 px layout
   (doc 06 rules still apply).
5. **Window chrome is protected** (CLAUDE.md) — layout work never touches it.

---

## Phases

### A. Bug fixes (no design needed) — 1 session
Send panel names + verdict-respecting actions; capability-aware Live tab (Bambu LAN vs
cloud-only vs Klipper); webcam black frame + Bambu snapshot 404; HellV0 Files
"connecting…"; phone edge-tab overlap.

### B. Shared building blocks — 1–2 sessions
PageHeader, FilterBar (one component for every list), EmptyState, a "fill" page grid, a
capability model the UI reads (`printer.capabilities`: console, macros, jog, extruder,
webcam, files, send, skew…). Settings restructured into a section list (left) + one
section at a time (right; phone: list → section). Mock Settings first.

### C. Fleet as the cockpit — mock first, then 1–2 sessions
Bigger cards that use the width (camera, state, progress/ETA, loaded spools/AMS, the one
next action: Plate cleared / Start next / Load spool). Beside or under the grid: what
needs me (attention), fleet queue head, recent finished jobs. Phone: one card per row
with the next action as a big button.

- [x] **C1 desktop** (`ui-phase-c1`): `frontend/src/fleet/` — cockpitLogic decides every
  card action / strip action in one place; phone still renders the old grid.
  Needs-you strip uses existing Attention kinds only: `print_finished` → Plate cleared,
  `maintenance:*` → Mark done. The brief's "Add to shopping list" example has no
  Attention item behind it (out-of-stock lives only in Inventory), so it is not shown;
  adding it means a new Attention kind, not a second source.
- [x] **C2 phone** (`ui-phase-c2`): `FleetCockpitPhone` below 760 px, same `useCockpit`
  hook as desktop (data + actions; cockpitLogic decides). Header "Fleet" + stats line
  (`PageHeader phoneStats`), Add printer in "⋯" and in the empty state; scrolling filter
  chips; stacked Needs-you rows; one card per row (camera max 160 px, 48 px action);
  Up next / Just finished collapsed with counts. The old phone grid now only shows
  while loading.

### D. One Send flow — mock first, then 1–2 sessions
One flow from every door (top-bar Send, phone Start print, Library file, Projects): pick
file → printer list with verdicts and full reasons → Print now / Queue / Fleet queue,
with actions only where the verdict allows. Retire the `/start` page. Library inspector
keeps a "Send…" button that opens the same flow.

- [x] **D** (`ui-phase-d`): `frontend/src/send/`. One `SendDialog`, held by `SendProvider`
  in the Shell. All doors call `useSend().openSend(fileId?)`: top-bar Send, phone Start print,
  Library "Send…" (replaces the inspector's send section), and a project plate's "Send…".
  `/start` redirects to Fleet and opens the dialog. The groups come from the server:
  `Verdict::group()` in `compat.rs` (Ready/Plate/Busy → now, Material/NoSpool/Offline → fix,
  the rest → cannot), returned as `CompatResult.group`. Buttons come from `result.actions`
  (`Verdict::actions()`). Offline sits in "Needs something first" with its reason and a
  Queue button (the job waits until the printer is back). The cannot group shows its reason
  only. Watch-only printers (Unsupported, CloudOnly) never take a queued job: `actions()`
  has no queue for them, the server refuses Send, Jobs board add/move and the API alike,
  their Jobs lanes are no drop or "Move to" target, and migration 0022 moved jobs already
  waiting in Bambu lanes to the fleet queue. The file step uses `GET /api/send/files?q=&limit=` (≤ 20 rows, newest
  first), which runs compat only on the rows it returns. Inline spool fix: the
  FilamentPicker lists spools of the file's material (blocked ones left out), loads through
  `POST /api/printers/{id}/spools/load`, then runs the check again. N copies = N `/api/send`
  calls: Print now starts the first and queues the rest on the same printer.

### E. Printer page — 1–2 sessions
Live tab laid out per capability (Klipper full controls; Bambu LAN reduced; cloud-only
watch-only with a clear "watch-only" state). Queue/Files/Spools tabs use the shared
building blocks so they stop being empty full-height panels. Phone: no gap under the
camera; controls in a sheet.

- [x] **E** (`claude/project-thread-ef7cwm`): the Live tab was already capability-aware (phase A).
  Now: no-camera printers drop the big empty box (watch-only drops it altogether and says why);
  phone gap under the camera gone; the phone controls sheet reaches the bottom; Files has no
  empty preview panel and a folder filter; an empty Queue offers "Send a file…"; the Load
  button stays in view on Spools. The printer's name is already the page header, so the tabs
  add no second `PageHeader`. The Spools layout waits for a mock.

### F. Jobs — 1 session
Queue board: lanes sized to content, horizontal scroll only when needed, Plate cleared
also reachable from Fleet. History filters → shared FilterBar (and printer History reuses
the same component). Phone queue: one lane at a time with a lane switcher.

- [x] **F** (`claude/project-thread-0fg00t`): lanes without cards are narrower (176 px), so
  eight fit a 1920 screen without scrolling; phone shows one lane with a switcher row; a
  watch-only lane no longer offers "Plate cleared" or counts as waiting for it (as Fleet
  already did). Already in place: Plate cleared on Fleet cards, and History (Jobs and
  printer) on the shared FilterBar. Printer History now lists Foreman's jobs above the
  Bambu Cloud history, which had pushed the filters below the fold.

### G. Library — 1 session
Denser grid/list toggle, inspector that doesn't hide the send step, phone file list.
(3D viewer stays in future ideas.)

- [x] **G** (`ui-phase-g`): Grid / List toggle (remembered; phones start on the list), a
  tighter grid, and the inspector's actions moved above the facts so "Send…" is on screen
  at 1280×800 and on phone without scrolling.

### H. Remaining pages — 1–2 sessions
Service, Projects/Templates, Tools, Filament polish (e.g. per-row "Make swatch" buttons
→ one action per selection), Attention page.

- [x] **H** (`claude/project-thread-5mv4hc`): Service lists printers without tasks on one line
  each and shows Snooze only when a task is due; templates are cards; Filament rows are ticked
  and one "Make swatches" action opens Tools with them selected; Export's lists fill the width
  and phone hides its how-to text; Attention cards share a row height and keep the picker with
  Assign. Audit: `.dev-logs/scratch/ui-audit-h/`.

---

## To fix in a later revision

Owner feedback waiting for a UI session. No mock needed first (owner, 2026-12-12).

- [x] (`claude/project-thread-52tfzd`: fleet queue as a band on top, printer lanes in a grid
  that wraps, equal heights, read-only printers folded, no dead buttons or instructions.)
  **Jobs → Queue board "looks horrible"** (desktop, 2026-12-12, after phase F). Seen in the
  screenshot: lanes cut off at the bottom and right with the scrollbar running across the
  cards; long printer names wrap (`Klepp_P1S_1`); six near-identical "Nothing queued" lanes
  while most of the page is blank; uneven lane heights; greyed-out "Start next now" buttons;
  watch-only printers take full lanes; a paragraph of instructions above the board.
  Direction to try: one full-width row per printer, watch-only ones folded away.

---

## Order and gates
A → B → C → D → E → F → G → H. B before the page work so every page builds on the same
pieces. C and D get mocked in the design artifact and approved before code. Each phase
ends with a fresh audit run (`.dev-logs/scratch/ui-audit-tool/`) of the pages it touched,
both widths, so improvements are checked against the same screenshots.
