# Filament tracking across printer types

Problem: filament tracking was designed around Klipper, where Moonraker reports usage
straight to Spoolman. Most printer types can't do that. Bambu has no Spoolman support and
only Bambu RFID spools report a remaining %, PrusaLink/OctoPrint/Marlin know nothing about
spools at all. This doc defines one model that covers all of them.

## Two separate questions per slot

Every printer has slots (a single extruder, N toolchanger tools, an MMU, or AMS units ×4
plus an external holder). For each slot Foreman must answer:

1. **What's loaded?** (identity)
2. **How much was used?** (usage)

They come from different places on different printers, so they're two capabilities, not one.

### Identity — `filament.identity`
| Level | Meaning | Who |
|---|---|---|
| `rfid` | Printer reports a unique spool id | Bambu AMS with Bambu RFID spools (`tray_uuid`) |
| `reported` | Printer reports material + colour, no unique id | Bambu AMS with third-party spools (user set type/colour on the printer) |
| `assigned` | Printer reports nothing; Foreman/user assigns a spool | Klipper (active spool), PrusaLink, OctoPrint, Marlin |
| `none` | Unknown | anything with nothing assigned |

### Usage — `filament.usage` (exactly ONE reporter per job, decided at job start, stored on the job)
| Source | Meaning | Who |
|---|---|---|
| `host_live` | The printer host reports usage to Spoolman itself; **Foreman never deducts** | Klipper + Moonraker with its `[spoolman]` pointed at Foreman (port 7912) |
| `foreman_stream` | Foreman streams the G-code and counts extrusion exactly | Marlin over TCP when Foreman streams |
| `foreman_progress` | Foreman deducts per-tool estimate × progress, live | Bambu (per AMS tray via the job's AMS mapping), PrusaLink, OctoPrint, Klipper without Moonraker spoolman (progress = each tool's own share of its extruded filament, read from the G-code), Marlin SD prints |
| `end_only` | Deduct once at the end | printers that report no progress |
| `none` | Tracking Off | — |

### Remaining — `filament.remain` (cross-check only, never the deduction source)
Bambu RFID spools report a remaining %; third-party spools report 0/-1. Show it next to
Foreman's weight; if they drift apart, raise an Attention item offering to sync. Never
overwrite silently.

## Uncertainty — spools hold a range, not a fake exact number
(Owner's idea, 2026-12-05.) Every deduction is a range of grams used; the spool keeps a
best estimate plus a min–max for what's left.

Per job, filament used is:
| What Foreman knows | Used range |
|---|---|
| Printing, no live usage feedback | 0 … full estimate |
| Finished successfully | estimate × (1 ± slicer error), default 5 % |
| Stopped (cancel/fail) at a confirmed progress p | estimate × (p ± progress error), default 10 % (50 % → 40–60 %) |
| Stopped, progress unknown / connection lost | estimate × (last confirmed p … 1) |
| Measured (`host_live`, `foreman_stream`) | near-exact (small measurement error) |

Example: 500 g spool, 100 g print. While printing with no feedback: 400–500 g. Success:
395–405 g. Fail at 50 %: used 40–60 g → 440–460 g.

Rules:
- Ranges accumulate as worst case, so the low end is a guaranteed minimum.
- **Reweigh resets** the range to 0 (manual weight entry or a scale).
- Display: `≈ 450 g (440–460)`. When the range gets wide (e.g. > 50 g or > 20 % of what's
  left) an Attention item suggests reweighing.
- Verdicts and reservations use the **minimum**: need > max → not enough (block);
  min < need ≤ max → "Might not be enough — reweigh to be sure" (warning, overridable).
  Shopping list uses the minimum.
- **Spoolman compatibility:** `remaining_weight` holds the best estimate; the range lives
  in an extra field, so other Spoolman clients see a normal spool.
- Error defaults (slicer 5 %, progress 10 %) are settings.
- Drivers must record on the job: the **last confirmed progress** and whether the
  **outcome is confirmed** (finished / failed / unknown).

## Rules
1. **Exactly once.** One usage reporter per job, recorded on the job row. Never two.
2. **Progress-based deduction is live and reconciled.** Deduct in small increments as
   progress moves (so spool weights and reservations stay current); at finish reconcile
   to the file's per-tool estimate; on cancel/fail stop at the progress fraction — never
   "assume the whole file was used" (the classic bug in naive integrations). Each
   deduction carries its uncertainty range (above).
3. **Identity changes drive assignment.**
   - Slot changes (Bambu tray inserted/removed, Moonraker active spool changed, user
     swap) are events.
   - `rfid` matching a spool's stored tray id → assign automatically.
   - `reported` material+colour matching exactly one in-stock spool → assign it, marked
     "assumed" until confirmed (owner, 2026-12-12; was: suggest it). The printer is not written.
   - Otherwise → Attention item "AMS 1 · slot 3: which spool is this?" with the shared
     FilamentPicker filtered to the reported material.
   - Slot emptied → unassign automatically.
4. **Verdicts follow identity confidence.** `rfid`/`assigned` → full Material/Colour
   checks. `reported` only → check material/colour from the printer, mark the spool
   "unconfirmed". `none` on a printer that can't detect → warning with a "Load spool…" fix,
   not a hard block.
5. **Tracking modes still apply.** Off disables everything here; External writes the same
   deductions to the external Spoolman; Full uses the built-in one.
6. **The Spoolman API on 7912 stays** for Klipper's `host_live` path.

## What the UI shows
Each spool chip (Fleet card, printer page, Send dialog) gets small signals: identity
(RFID / reported / assigned / unknown), usage source ("measured by Klipper", "estimated
from progress", "counted while streaming"), and the uncertainty range when there is one.
Bambu RFID slots show AMS % beside Foreman's grams.

## Build order (owner decision 2026-12-05: drivers first)
1. **New drivers first** — OctoPrint → PrusaLink → Marlin over TCP. Each declares its
   capabilities and its `filament.identity/usage` values honestly, records per-tool
   estimates, last confirmed progress and outcome confidence on the job, and uses the
   existing Foreman deduction path for now. No driver writes to Spoolman directly.
2. **Driver-agnostic engine:** the per-job reporter decision, progress-based deduction
   with reconcile/cancel rules, and the uncertainty ranges + reweigh reset — upgrading
   every driver at once. Tested on Sim (with and without Moonraker spoolman) and
   OctoPrint-sim, plus a lost-connection case on Ender3-sim.
3. **Bambu:** AMS slot events, RFID auto-assign, reported-type suggestions, per-tray usage
   from the job's AMS mapping, remain % cross-check. Read-only against the real A1/P1S.
4. Phase E (capability-driven printer page) can run before or after the engine; the
   drivers already expose capabilities, so the page adapts when it lands.
