# 22 · Users, admin and permissions

Status: plan, 2026-12-17. Nothing built yet. Read with docs 13 (handoff) and 06 (phone rules).

## Where we are today (checked in the repo)

- One account only: `admin_user` table with a `CHECK (id = 1)` row (migration 0006).
  `crates/foreman-core/src/auth.rs` = Argon2id hashing, tokens stored as SHA-256,
  setup code `XXXX-XXXX`, sessions, API keys. `reset-admin` CLI replaces the admin.
- `crates/foreman-server/src/auth.rs::require_auth` gives every request an
  `AuthCtx { username, kind: Session | ApiKey{id, printer_id} }`. Anything signed in can
  do everything. The only limits: slicer keys (printer-bound, slicer routes only) and the
  MCP policy per key (`mcp_key_policy`: tool list, destructive yes/no, rate).
- Desktop Mode A: in-process session before setup, loopback only.
- Spoolman port (spoolman-rs) has NO auth on purpose (Moonraker, OctoPrint, Home
  Assistant, Orca connect to it). Only Origin/Host guards.
- Push subscriptions are global, not tied to a person.
- Frontend: `frontend/src/auth/SecuritySettings.tsx` (password, API keys, MCP keys).

## How others do it (searched 2026-12-17)

- OctoPrint: groups Guests / Read-only Access / Operator / Admins, new users default to
  Operator, admin creates users in Settings > Access Control, instance-wide (no per-printer).
  https://docs.octoprint.org/en/dev/features/accesscontrol.html
- SimplyPrint: one base role per member + yes/no permissions (Can print, Can cancel,
  Cancel others' prints, Emergency stop, Send G-code, See camera, Edit/Add/Delete
  printers, queue re-order/approve, Can invite users...). "Access all printers" toggle or a
  printer list. Additive time-bound "workgroups" (active from / expires after). Users can
  only assign roles at or below their own.
  https://help.simplyprint.io/en/article/user-groups-and-permissions-what-each-one-controls-1284ueh/
  https://simplyprint.io/features/multiple-users/workgroups.md
- Moonraker: users + one API key + trusted clients, JWT 1 h + refresh, oneshot tokens for
  websockets/downloads, no roles. https://moonraker.readthedocs.io/en/latest/external_api/authorization/

Take from them: OctoPrint's simple presets, SimplyPrint's per-printer scope, "cancel own vs
cancel others", "assign only at or below your level", and time-bound access.
We already have Moonraker's model (sessions, keys, short URL tokens).

## Model

### People
- `user` table replaces `admin_user`: id, username (unique, case-insensitive), display
  name, password_hash, role_id, all_printers (bool), expires_at (null = never),
  disabled_at, must_change_password, created_by, created_at, last_seen_at.
- Exactly one **Owner** (migrated from the old admin, id 1). Owner can't be deleted,
  disabled, demoted or limited. `reset-admin` CLI resets the Owner. Ownership can be
  handed to another Admin (Owner only, password re-entry).
- Always at least one active Owner/Admin: the server refuses a change that would leave none.

### Roles (presets first, custom later)
| Role | For | Short version |
|---|---|---|
| Owner | you | everything, incl. people, backups, remote access |
| Admin | trusted co-runner | everything except ownership transfer |
| Operator | someone who runs prints | print, control, filament, library; no printer setup, no system settings |
| Viewer | family, customers, wall screen | watch printers, camera, queue, spools; change nothing |

Phase 3 adds custom roles: copy a preset, flip toggles. Rule: you can only create or assign
a role whose permissions are all ones you have yourself.

### Permission catalogue (one Rust enum, `snake.case` string ids, the frontend gets the list)
Grouped the way the app's pages are, so the role editor reads like the app.

- **Fleet**: `fleet.view`, `camera.view`
- **Printing**: `print.start` (send, queue, re-print), `print.control_own` (pause/resume/
  cancel prints you started), `print.control_any`, `print.estop`
- **Printer hands-on**: `printer.jog` (move, home, temps, fans, filament load),
  `printer.console` (terminal, macros, raw G-code, SSH), `printer.files` (SD/printer files
  delete/rename)
- **Printer setup**: `printer.manage` (add/edit/delete printers, paths, cameras, slicer keys,
  Bambu accounts, firmware/board tools)
- **Queue**: `queue.view`, `queue.manage` (re-order, remove others' items)
- **Library**: `library.view`, `library.upload`, `library.delete`
- **Slicer**: `slicer.use`, `slicer.presets` (edit shared presets)
- **Filament**: `filament.view`, `filament.edit` (spools, weights, AMS slot assign,
  confirm Attention items), `filament.catalogue` (filaments, vendors, swatches)
- **Calibration**: `calibration.run` (CaliStar, ShakeTune, anything that moves the machine)
- **Maintenance & projects**: `maintenance.log`, `maintenance.manage`, `projects.edit`
- **Self**: `self.notifications`, `self.api_keys` (own keys, capped to own permissions)
- **Admin**: `users.manage`, `settings.system` (backup/restore, remote access, network,
  global theme, integrations), `audit.view`

Preset mapping:
- Viewer = fleet.view, camera.view, queue.view, library.view, filament.view, self.notifications
- Operator = Viewer + print.start, print.control_own, print.estop, printer.jog,
  printer.files, slicer.use, filament.edit, library.upload, maintenance.log, projects.edit,
  self.api_keys
- Admin = all except ownership transfer. Owner = all.

### Printer scope
- `all_printers = true`, or a list in `user_printer (user_id, printer_id)`.
- Phase 2: printer groups (tags) so "the Voron room" can be granted at once.
- Out of scope printers are invisible (list, WebSocket events, search, MCP, push) — not
  just greyed. Exception for later: "see but can't touch" toggle like SimplyPrint.

### Who started it
- `job.started_by_user_id` and `queue_item.added_by_user_id` (null for old rows and
  for prints started on the printer itself). Drives `print.control_own` and "your print
  finished" notifications. Prints started outside Foreman count as nobody's: only
  `print.control_any` can touch them.

### Sessions, keys, integrations
- `auth_session.user_id`. Disabling a user, changing their role or scope, or a password
  reset deletes their sessions (forced re-login on next request).
- `api_key.user_id`: a key acts as its owner, never more. Existing keys migrate to the Owner.
  Slicer keys stay printer-bound (unchanged). MCP policy stays and is capped by the owner's
  permissions (destructive tools need the matching permission too).
- Desktop Mode A in-process session = Owner.
- Spoolman port: unchanged by default (keeps Moonraker/OctoPrint/HA working). New optional
  setting "Require an API key on the Spoolman port" (off by default; `X-Api-Key`) for people
  exposing it wider. Document that Foreman's own UI writes spools through `/api` with permissions.

### Audit log
- `audit_event`: at, user_id, via (session/api_key/mcp/system), action id, target
  (printer/job/spool/user id), summary, ip. Written for every mutating route and every
  user/role change. Kept 180 days. Viewable with `audit.view`, filter by person/printer.

### Enforcement (this is what keeps it honest)
1. A route table: every `/api` route declares its permission (and whether it is
   printer-scoped and which path param is the printer id). `require_auth` checks it before
   the handler. **Deny by default**: a test walks the router and fails if any route has no
   declared permission. This stops new features from silently being open to Viewers.
2. Printer-scoped checks in handlers where the printer comes from the body (send, queue).
3. WebSocket `/ws/events`: filter events per connection by the user's printers.
4. `GET /api/auth/me` returns user, role, permission ids, printer ids, expires_at. The
   frontend uses it to hide pages and lock buttons; the server is still the judge.
5. Matrix test: for each preset role × a sample of routes → expected 200/403.

## Workflows

**W1 Add a person (invite link, no email server needed)**
Settings → People → Add person → name, role, printers (all / pick), optional "access
ends" date → Create. Foreman shows a one-time invite link + QR, valid 48 h, single use.
The person opens it on their phone, picks a username and password, lands on Fleet already
signed in. Admin sees them as "Invited" until used; can copy the link again or cancel.
Fallback for no-phone setups: "Set a temporary password instead" (must change at first login).

**W2 Signed in as Operator/Viewer**
Sees only allowed pages and printers. Pages they can't open are not in the nav. Actions
they can't do are shown locked (lock icon, tooltip "Needs: Cancel others' prints — ask
an admin") rather than hidden, so people understand why. Phone rules (doc 06) apply.

**W3 Ask for access (phase 3)**
Tapping a locked action offers "Ask for access". Admins get an Attention item + push:
"Anna wants to cancel jobs on Voron 2.4" → Allow once (one-time grant, 1 h) / Add to
her role / Decline. Logged in the audit log.

**W4 Manage a person**
People list: name, role chip, printers, last seen, status (active / invited / expires
in 3 d / disabled). Row actions: change role, printers, access end date, Reset password
(new one-time link), Sign out everywhere, Disable, Delete (their jobs keep "by Anna (deleted)").

**W5 Wall screen / kiosk (phase 3)**
Settings → People → Add a screen → pairing code shown; enter it on the screen device →
long-lived Viewer device session with no password, listed under People → Screens, revoke
any time. Optional "camera off" for screens in public places.

**W6 Myself**
Avatar menu → My account: display name, password, my devices/sessions (revoke), my API
keys, my notifications (which events, which printers), theme preference (per user, falls
back to global theme).

**W7 Notifications per person**
Push subscription belongs to a user. Event filter: only printers in scope. New default
event "My print finished/failed" for prints you started. Admin-only events (backup
failed, printer offline) go only to people with `settings.system` / `printer.manage`.

**W8 Locked out**
Owner forgot password → `foreman-server reset-admin` (existing CLI, now resets the
Owner and signs out only the Owner). Admins can reset anyone below them from the UI.

**W9 Who did that?**
Settings → Activity: list of audit events, filter by person / printer / type. Printer
page and job detail show "Started by Anna", "Cancelled by Thomas".

## Phases (each its own PR)

- **Phase 1 — people + presets**: `user` table and migration from `admin_user`, preset
  roles, permission enum, route table + deny-by-default test, `/api/auth/me`, sessions and
  API keys bound to users, user CRUD API with "at or below your level" + last-admin
  guards, invite links, audit log table + writes, CLI keeps working. Minimal People page
  (list, add via invite, change role, disable, reset). Frontend hides/locks by `/me`.
- **Phase 2 — scope + ownership**: per-printer scope, WebSocket/search/MCP/push filtering,
  `started_by` on jobs and queue, own vs any control, per-user push and theme, My account
  page, Activity page.
- **Phase 3 — extras**: custom roles, time-limited access, ask-for-access flow, wall
  screens, printer groups, optional Spoolman-port key.

Later/parked: print allowances (grams or hours per person per month), SSO/OIDC.

### Phase 1 as built (2026-12-17, branch `users-phase1`)
- Migration `0035_users` (0033/0034 are taken by the open slicer PR). `admin_user` stays,
  kept in step with the owner's row, for one release.
- Route table: `crates/foreman-server/src/route_perms.rs`; tests in `route_perms_tests.rs`
  parse `api_routes()` and fail on any route without an entry. MCP calls go through the
  same check (`auth::check_in_process`) and are audited with `via = "mcp"`.
- Invite and reset links are `/join#fmi_…`: the token stays in the fragment and is sent in
  a POST body, so it never lands in an access log. The invitee picks their username.
- An access end date is set at invite time and on the person (time-limited access came
  forward from phase 3 because it was one column).
- Until phase 2: pause/resume/cancel all need `print.control_own` (no `started_by` yet);
  `/me` returns `printer_ids: []`; WebSocket events are not filtered per person; MCP
  settings need `settings.system`.
- Browser check: `bash scripts/users-e2e.sh` (throwaway server on 9196).

## Claude Code brief — Phase 1 (one block, ready to send)

Users and permissions phase 1 (project doc 22). Branch users-phase1 from main.
1. Migration: new `user` table (username unique nocase, display_name, password_hash,
   role, all_printers default 1, expires_at, disabled_at, must_change_password,
   created_by, created_at, last_seen_at). Copy admin_user row 1 in as role owner, keep
   admin_user readable for one release. Add user_id to auth_session and api_key (existing
   rows -> owner).
2. foreman-core: `Permission` enum with string ids and the 4 preset roles exactly as in
   doc 22 (owner, admin, operator, viewer). AuthCtx gains user_id, role, permissions.
   Desktop Mode A in-process session = owner. reset-admin resets the owner only.
3. Route table: every /api and /ws route declares a permission. require_auth checks it,
   403 with "needs <permission>". Test that walks the router and fails on any route
   without one. Matrix test: each preset role against a sample of routes.
4. API: GET /api/auth/me; users list/create/update/disable/delete; invite links (48 h,
   single use, stored hashed) and redeem; reset-password link; sign out everywhere. Guards:
   assign only roles at or below your own, owner untouchable, never zero active admins.
   Role/disable/reset kills that user's sessions.
5. audit_event table; write one row per mutating request and per user change.
6. Frontend: People section in Settings (list, add person -> invite link + QR, change
   role, disable, reset, delete). Nav and buttons read /me: hidden pages, locked buttons
   with a "Needs: ..." tooltip. Follow docs/06 phone rules.
7. Tests on simulators only. Leave the Spoolman port and slicer keys unchanged.
Edit, fmt and commit as separate steps. check-all, PR, 4-line report. Don't merge.

## UI brief for Claude Artifacts (People screens)

Add to the Foreman UI demo, Settings → People, in the Fieldwork design language:
1. People list: rows with avatar initial, name, @username, role chip (Owner/Admin/
   Operator/Viewer), printers ("All printers" or "3 printers"), last seen, status badge
   (Active, Invited, Expires in 3 d, Disabled). Filter chips by role. "Add person" button.
   Phone: rows become cards, actions in a sheet.
2. Add person sheet: name, role picker as 4 cards each with a 2-line "can / can't"
   summary, printers (All / pick with printer thumbnails), optional "Access ends" date.
   Result step: invite link with copy button, QR code, "valid 48 h, single use", plus a
   small "Set a temporary password instead" link.
3. Person detail: header with role and status; tabs Access (role, printers, end date),
   Devices (sessions with last IP/device, revoke), Activity (their audit events). Danger
   zone: Reset password, Sign out everywhere, Disable, Delete.
4. Role view: permissions grouped by page (Fleet, Printing, Printer hands-on, Printer
   setup, Queue, Library, Slicer, Filament, Calibration, Maintenance, Admin) with a
   checkmark grid across the 4 roles. Read-only for presets, "Duplicate as custom role" button.
5. Locked-action pattern: a normal button with a small lock, tooltip/popover "Needs: Cancel
   others' prints. Ask an admin" + "Ask for access" button. Show on the printer page cancel
   button as the example.
6. Invite redeem page (what the new person sees on their phone): Foreman logo, "Thomas
   invited you as Operator", username + password fields, Join button.
7. Activity page: timeline list with person, action, target, time; filters by person,
   printer, type.
