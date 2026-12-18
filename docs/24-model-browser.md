# W24: Models tab — browse MakerWorld and Printables inside Foreman (plan, 2026-12-17)

Goal: a **Models** section (in the rail, below Library) where you browse and search MakerWorld and Printables
(Bambu Studio–style), open a model, read its licence, pick a print profile or files, and
**Import** it into the Library in one click. From there it goes straight into the existing
flows: 3D viewer (PR 90), Slicer workspace (doc 16), Send panel.
Status: planning only. Mock brief for the UI demo artifact: doc 25.

## 1. What the two OrcaSlicer plugins teach us (read 2026-12-17)
Sources: [Royrdan/orca-makerworld-tab](https://github.com/Royrdan/orca-makerworld-tab) v0.4.0
(`makerworld_tab.py`, MIT) and
[tommasobbianchi/OrcaSlicer-Model-Search-Plugin](https://github.com/tommasobbianchi/OrcaSlicer-Model-Search-Plugin)
v0.5.1 (`search_engine.py`, `LEGAL_ANALYSIS.md`, MIT). Both are Python plugins with a web-page
UI; the Python side does all HTTP. Same split we want: our UI, Rust does the requests.

**MakerWorld** (unofficial web API, same calls the site makes)
- Base `https://makerworld.com/api/v1/` (orca-makerworld-tab, endpoints "verified 2026-11-25").
  The search plugin uses the same services on `https://api.bambulab.com/v1/`, which avoids
  makerworld.com's Cloudflare layer. Prefer `api.bambulab.com`; probe both.
- Public, no login: `search-service/homepage/nav` (home tabs), `search-service/select/design/nav2`
  (feeds, paged by `seed`), `search-service/select/design2` (search + `orderBy` + filters:
  category, licence, `designCreateSince`, `model_tag`), `search-service/select/design/makerlab`,
  `design-service/contest/list`, `design-service/design/<id>` (detail incl. `instances` =
  print profiles, `modelId`), `design-service/design/<id>/instances`,
  `design-service/published/<uid>/design` (designer's models),
  `comment-service/commentandrating?designId&type=2` (print reviews, which profile was used).
- Category tree + sort/filter lists are only in the `/en/3d-models` page's `__NEXT_DATA__`;
  the plugin keeps a snapshot (2026-11-25) as fallback. Do the same: ship a snapshot, refresh
  weekly.
- Sorts: `hotScore` Trending, `newUploads`, `downloadCount`, `likeCount`, `boosts`, search adds
  `score` Best match. Licences: CC0, BY, BY-SA, BY-ND, BY-NC, BY-NC-SA, BY-NC-ND,
  "Standard Digital File License" (personal use, no redistribution).
- A **print profile ("instance")** carries: title, printer model (`devProductName`), other
  compatible printers, nozzle, plates (name, minutes, grams, thumbnail), filaments (type,
  colour, grams), needs AMS, rating, downloads/prints, `profileId`, 3MF size.
- **Download needs a Bambu account token.** Two known shapes, and the plugins disagree:
  - A: `GET makerworld.com/api/v1/design-service/instance/<instanceId>/f3mf?type=download`
    with `Authorization: Bearer <token>` → `{name, url}` (Royrdan, verified 2026-11-25).
  - B: `GET api.bambulab.com/v1/iot-service/api/user/profile/<profileId>?model_id=<modelId>`
    with Bearer → `{url}`, a signed CDN link that lives about 5 minutes. The search plugin says
    shape A "is dead". `modelId` is the alphanumeric id (e.g. `US2262…`), not the URL number.
  - => Probe both. Mint the URL **only when Import is pressed**, never while listing profiles
    (a Benchy has 91 profiles).
- Sign-in: `POST api.bambulab.com/v1/user-service/user/login` with password, or email code
  (`user/sendemail/code` type `codeLogin`), or TFA (`bambulab.com/api/sign-in/tfa`).
  **Foreman already has this**: Settings → Integrations → Bambu Cloud (doc 07 §B) signs accounts
  in (password / code / token), seals tokens with `SecretBox`, and raises an Attention item
  when a token is rejected. The Models tab reuses those accounts. No new login code.
- Personal (signed in, later): `my/favorites/listlite`, `my/design/like`,
  `my/favorites/download/designs`, collections `PUT my/design/favoriteslist` on
  `api.bambulab.com/v1/design-service/`.

**Printables** (public GraphQL, no login for files)
- `POST https://api.printables.com/graphql/`. Search: `searchPrints2(query, limit) { items { id
  name slug image { filePath } license { name } user { publicUsername } } }`. The HTML search
  page is behind a Cloudflare challenge; use only the API.
- Files: `print(id) { stls { id name } }`, then per file the mutation
  `getDownloadLink(id, printId, fileType: stl, source: model_detail) { ok output { link } }`.
  (Search plugin: the older "derive the STL path from `filePreviewPath`" trick 404s for newer
  uploads.) Images at `https://media.printables.com/<filePath>`.
- Still to find by probe: feed/category queries, sort options, 3MF and G-code file types
  (`fileType` values other than `stl`), detail fields (description, gallery, print settings).
  Do it like the plugins did: read the queries the printables.com frontend sends.

**Terms** (checked 2026-12-17)
- Printables ToS ([prusa3d.com](https://www.prusa3d.com/page/printables-com-terms-of-service_231249/),
  effective 15 Oct 2026) has no clause on bots or APIs. 4.3: use "in the usual manner";
  2.6: other users' files only under their licence. 3.2 bans inflating downloads/likes.
- Prusa now runs an official MCP server for AI clients
  ([MCP terms 2026-11-01](https://www.prusa3d.com/p/prusa-mcp/prusa-mcp-terms-and-conditions-2026-11-01/index.md))
  that covers Printables, but 6.2 forbids building a "competing or derivative service" on it.
  Not a fit for Foreman; the public GraphQL is the route.
- MakerWorld publishes no API and no third-party clause
  ([Bambu MakerWorld FAQ](https://wiki.bambulab.com/en/makerworld/faq)). The API is unofficial and
  can change any day.
- Rules we follow, same as both plugins: one user, their own account, downloads only when they
  press Import, licence shown before Import, nothing re-hosted or shared, polite request rates,
  no Cloudflare/challenge circumvention, no fake download/like traffic.

## 2. Decisions
1. **Our UI, not an iframe.** Fieldwork cards, Inspector, filters. The site's own page is one
   click away ("Open on MakerWorld").
2. **Rust does every request** (`foreman-core/models_web/`), desktop and server alike, so the
   phone works too and no tokens or third-party JS reach the webview.
3. **One `ModelSource` trait**, two adapters:
   `home() · categories() · search(q, filters, sort, cursor) · detail(id) · variants(id) ·
   reviews(id, cursor) · resolve_download(variant) -> Vec<RemoteFile> · parse_url(url)`.
   A "variant" is a MakerWorld print profile or a Printables file. Common card/detail types so
   the UI has one renderer.
4. **One importer** shared by both sites (and later by a pasted URL, Thingiverse etc.):
   download job → Library folder → parse/thumbnail (existing store) → write source metadata.
5. **Images go through Foreman** (`/api/models-web/img?u=`), allow-listed to the sites' CDNs,
   cached on disk (LRU, 200 MB default). Keeps Tauri CSP tight and avoids hotlink trouble.
6. **Cache + rate limit per host**: feeds 10 min, detail 1 h, category snapshot 7 days; at most
   2 requests/s and 4 in flight per site; back off on 429/5xx. Plain `Foreman/<ver>` user agent
   first; the probe records whether a site insists on a browser one.
7. **No login for browsing.** MakerWorld Import asks for a Bambu Cloud account only at that
   moment, inline (W6).
8. **Licence is data, not a popup.** Shown on the card (badge), in the detail above Import, and
   for ever after on the Library file. Foreman never blocks a print because of a licence; it
   warns where it matters (W9).

## 3. Workflows

### W1 Open the Models tab
**Models is its own main section in the rail, right below Library** (`/models`; owner,
2026-12-17: "put it as a main tab below library"). It is not a tab inside Library. Imports
still land in the Library (W4), and the Library file shows where it came from (W8).
Models opens on the last site used (MakerWorld | Printables chips at the top; "Both" mixes
search results with a site badge). Home = the site's feeds as rows (MakerWorld: Trending,
Staff picks, New, each category; Printables: whatever the probe finds: Trending, Featured,
New). Each row has "More" → full grid. Infinite scroll in grids.
Also reachable from: command palette ("Search models: benchy" action, Ctrl+K), Slicer workspace
"Add part → From MakerWorld/Printables" (later), empty Library state ("Find something to print").

### W2 Search and filter
One search field. Enter = search the current site. Filter bar (shared FilterBar from phase F):
category, licence (with a "commercial use OK" shortcut = CC0/BY/BY-SA/BY-ND), sort, date,
and for MakerWorld "Fits my printers" (keeps models with a profile for a printer model in the
fleet, from the Bambu printers' model codes). Active filters show as removable chips. Results
grid of cards: cover, title, designer, licence badge, downloads/likes, and an **In Library**
badge if already imported. Clear empty state ("No models match. Remove a filter").

### W3 Model detail (Inspector, not a page jump)
Click a card → Inspector opens on the right (desktop), full page with back (phone).
Sections top to bottom:
1. Gallery (cover + images, arrows, click = large view inside the Inspector).
2. Title, designer (click → designer's models in the grid), stats, tags.
3. **Licence card**: name, one-line plain-English summary, what it allows (✔ share, ✔ remix,
   ✖ commercial…), link to the full text.
4. **Variants**:
   - MakerWorld: print profiles list, recommended first (site default, then most downloaded).
     Each row: printer model, nozzle, plates count, time, grams, colours/AMS, rating, and a
     **fleet fit** verdict using the Send panel words: ✔ "Fits A1, P1S", ⚠ "For X1C; slice for
     your printer", ✖ "Needs AMS (4 colours), none in the fleet". Expanding a row shows plates
     (thumb, time, grams) and filaments (colour + type + grams) next to what's loaded in the
     fleet.
   - Printables: file list with checkboxes (name, type, size), "Select all"; print settings if
     the API gives them.
5. Description (collapsed, "Show more"), reviews (MakerWorld: rating + which profile + photos).
Sticky footer: **Import** (primary, with the chosen profile/files named on the button:
"Import 'A1 0.4 PLA' (3MF)"), **Import & slice**, **Open on site**.

### W4 Import
- Press Import → toast "Importing 'Cable clip' from MakerWorld…" with progress; Inspector stays
  usable, user can keep browsing. Several imports queue (Library transfer list already exists).
- Files land in `Library/Models/<Site>/<Model title>/`, folder name cleaned, a second import of
  another profile goes into the same folder. Cover image saved as the folder thumbnail.
- Done → toast "Cable clip is in the Library" with **Open** (Library Files, file selected),
  **Slice** (Slicer workspace), **Undo** (moves it to Trash).
- Card now shows **In Library**; detail's Import button changes to "In Library · Open" and the
  variant row gets "Imported 17 Dec".
- Dedupe: same site + model + variant already imported → offer Open instead; same file hash
  from elsewhere → import anyway but link both to one source record.

### W5 Import & slice / Import & send
- **Import & slice**: Import, then the Slicer workspace opens with the file and the best-fitting
  printer preselected (the one the fleet-fit verdict named).
- MakerWorld profile already sliced for an exact match (e.g. 3MF profile for A1 0.4 and the
  fleet has an A1)? The 3MF is a project, not G-code, so it still goes through the Slicer;
  Foreman keeps the profile's plate layout and filaments (assemble-list / 3MF path in doc 16).
- From the Library file Inspector everything else is unchanged: Send panel, project, etc.

### W6 Sign in for MakerWorld (only when needed)
Import on MakerWorld with no Bambu Cloud account → the footer turns into an inline sign-in
block inside the Inspector (no modal): "MakerWorld needs your Bambu account to download.
[Use account: Home (Bambu) ▾] or [Sign in…]". Sign in reuses the Bambu Cloud form (password, or
email code for Google/Apple accounts) inline; on success the import continues by itself.
Settings → Integrations → Bambu Cloud gets a "Use for MakerWorld downloads" radio per account.
Token rejected (401) → same Attention item as the cloud monitor ("Sign in again"), and the
import waits in the transfer list as "Waiting for sign-in", resumes after.

#### W6a Accounts per person and the MakerWorld default (owner, 2026-12-17)
- Each person may add their own Bambu account (My account). Their imports and their "My
  MakerWorld" lists (saved, liked, downloaded) use only that account.
- An admin (Settings → System) designates **one** MakerWorld default account. It is either a
  shared account that nobody owns, or the admin's **own** account (an opt-in only that person
  can make). People without their own account import through the default; with no default
  set they are told to sign in. Downloads through a personal default count against that
  person's MakerWorld daily limit. The token is never shown to anyone.
- This replaces #117's "shared account fallback" setting. Migration 0038 makes a shared
  account marked "Use for MakerWorld" the default.

#### W6b Printables sign-in: probe 2026-12-17 (read-only), not built
- **Download needs a signed-in Printables user.** `getDownloadLink` without one answers
  `turnstile_verification_failed`. Thingport issue #541 (2026-12-08) reports that the same
  mutation answers `ok: true` with `Authorization: Bearer <the user's Printables sign-in
  token>` and no Turnstile token. The maintainer says Printables "now started requiring
  signed in status for downloading files". Not verified here: Foreman has no Printables token.
- **The sign-in itself is a browser flow with a captcha.** printables.com signs in through
  the Prusa Account (`account.prusa3d.com`, a Django form with a CSRF token and **reCAPTCHA**
  on the email/password form; probe: 1 GET, plain `Foreman/` UA). There is no public OAuth
  client or device flow for third parties. Foreman must not post that form itself.
- So a server-side password sign-in is out. The owner chose (2026-12-17): **a sign-in
  window in the desktop app, plus pasting a token as the fallback** (web and phone).

#### W6c Printables sign-in: flow (built)
- **Where the token is.** printables.com keeps its API sign-in in the cookie
  `auth.access_token` (value `Bearer <token>`, percent-encoded). Thingport's Printables
  manifest names the same cookie. Its docs say the sign-in lasts **about two hours** and
  only the browser renews it. Not seen live here: Foreman has no Printables account to try.
- **Check before keeping.** `query PrintablesMe { me { id } }` with the token. Probe
  2026-12-17: signed out it answers HTTP 401 `user_is_not_authenticated`, and with a bad
  token HTTP 401 `Token is invalid`. A refused token is never stored.
- **Lifetime.** If the token is a JWT, its `exp` claim (read, not verified) becomes
  `expires_at`, shown as "expires …". Otherwise the expiry is unknown until Printables
  refuses the token.
- **Desktop window** (`crates/foreman-desktop/src/printables_login.rs`):
  - "Sign in to Printables" opens a separate window (`printables-login`) on
    `https://www.printables.com/login`, with the system title bar.
  - The window is **incognito**, so its session is not kept, and it loads https pages only.
  - The person signs in there and solves any captcha themselves. Foreman automates nothing
    in that page.
  - Every second Foreman reads only printables.com's `auth.access_token` cookie. Once a
    real one appears, the window closes and the page sends the token to
    `PUT /api/me/printables`.
  - The window closes after 15 minutes with no sign-in. Closing it cancels.
  - Its capability file `capabilities/printables-login.json` grants nothing. Remote pages
    have no IPC, and `default.json` stays untouched.
- **Paste fallback** (My account, web and phone): the steps are in `PASTE_STEPS`
  (`frontend/src/api/printables.ts`).
  1. Sign in at printables.com.
  2. Open the developer tools → Cookies → `auth.access_token`.
  3. Copy its value and paste it into Foreman.
  The value may include the `Bearer ` prefix and percent-encoding.
- **API** (any signed-in person, their own only):
  - `GET /api/me/printables` → `{sign_in: {expires_at, rejected_at, updated_at} | null,
    usable}`.
  - `PUT {token}`: 400 `invalid_token` / `token_expired` / `token_rejected`; on success the
    status.
  - `DELETE` signs out.
  - The token is stored sealed (SecretBox, table `printables_account`, migration 0039),
    one per person, and is never returned.
- **Import.** A Printables import downloads with the importer's own token. Without one it
  answers 409 `needs_sign_in`, so the UI shows "Open on Printables" and "Sign in to
  Printables to import". With an expired one it answers 409 `printables_signed_out`.
- **Expiry.** An expired token, or a refusal confirmed by the `me` check, raises
  "Sign in to Printables again" (`printables_sign_in:<user>`) for that person only. A new
  sign-in clears it.
- **Open.** With two-hour tokens, people will sign in again often. Renewing needs the
  site's refresh flow, which is not built: Foreman would have to act as printables.com's
  own client. Check the real lifetime with the first live sign-in.
- **The sign-in is now optional** (W6d). A sign-in only adds direct import of the files
  picked in Foreman.

#### W6d Printables without a sign-in: the download window (built)
- **Re-probe 2026-12-18 (signed out, read-only, 3 requests; `scripts/printables-anon-probe.sh`).**
  - `getDownloadLink` with no token answers `ok: false`, `turnstile_verification_failed`.
  - The model's file list carries no file links, only preview images.
  - In a browser anyone can download, because the page passes Cloudflare Turnstile first.
    Foreman must not imitate or solve that check.
- **The owner chose (2026-12-18): a download window in the desktop app.**
  1. With no usable sign-in, the Printables footer shows "Download on Printables" and
     "Download & slice".
  2. The desktop app opens the model's files page
     (`https://www.printables.com/model/<id>/files`) in its own window,
     `printables-download`.
  3. The person presses Download there themselves. Printables runs its check in that
     real browser.
  4. Foreman catches the downloads (Tauri `on_download`) into
     `<app cache>/printables-downloads/<run>/`.
  5. Once no more downloads come for 3 s, it closes the window.
  6. The page reads each file once (`printables_take`, which deletes it) and sends them
     to `POST /api/models-web/printables/hand-import?model_id=<id>` (multipart; permission
     Upload to the Library).
- **Foreman automates nothing in the page.** It doesn't click, read cookies, or solve the
  check.
  - The window is incognito, loads https pages only, and closes after 15 minutes without a
    download.
  - Its capability file `capabilities/printables-download.json` grants nothing.
    `default.json` is untouched: app commands need no capability entry.
- **Hand import (server).**
  - The model's detail is fetched as for a normal import, and the files go to
    `Models/Printables/<title>/` with the model's source and licence (W8).
  - Each file is matched to its Printables file by name (case ignored), else by a unique
    size, else `upload:<name>`.
  - A "Download all" `.zip` is unpacked: folders dropped, system junk skipped, at most 500
    files and 4 GiB.
  - No Printables token is used.
- **Web and phone** have no such window. The footer offers "Open on Printables" and sign-in
  (paste fallback), plus a hint that the desktop app imports without an account.
- **Not seen live:** a real download through the window. That needs a person pressing
  Download, which Foreman must not do itself.

### W7 Paste or drop a link
Paste a MakerWorld/Printables model URL into the Models search field, the command palette, or
drop it on the window → opens that model's detail. A `profileId` in the URL preselects that
profile. Unknown URL → "Foreman can't open links from this site yet."

### W8 Provenance on the Library file
Library file Inspector gets a **Source** section for imported files: site, model title (link),
designer, licence badge + summary, variant name, imported date, "Check for update"
(compares the site's updated time; new version → "Import new version" keeps the old one).
Library list gets a small site icon on imported files and a filter "From MakerWorld /
Printables / Own files".

### W9 Licence follow-through (light touch)
- NC licences: when an imported NC file is added to a Project, or later to a Shopify-linked
  order (doc 99), show a ⚠ line "Non-commercial licence (CC BY-NC) — check you may sell this".
  Never blocks.
- BY licences: Project/Library export of a file includes an attribution line (title, designer,
  link, licence).

### W10 Site down or API changed
Each adapter reports health (last OK, last error). If a call fails with a shape the parser
doesn't know: the site's chip shows "⚠ Not reachable — Open the site instead" with the site
link, the rest of Foreman is untouched, and the error is logged for the maintainer. A failed
download leaves nothing half-written in the Library (temp file, then move).

### W11 Later (not v1)
MakerWorld likes/collections/download history ("My MakerWorld" row on Home), save to
collection, follow designers; Printables account; more sites (Thingiverse needs a token they no
longer issue; Nexprint/Makeronline are login-only, per the search plugin's table); "Add part
from MakerWorld" inside the Slicer; offline "saved searches".

## 4. Backend shape (for Claude Code, later)
- `foreman-core/src/models_web/` : `mod.rs` (trait, common types), `makerworld.rs`,
  `printables.rs`, `http.rs` (reqwest client, per-host limiter, cache), `import.rs`,
  `licence.rs` (code → name, summary, allows/forbids flags).
- Migration `00xx_library_source.sql`:
  `library_source(entry_id → library_entry, site, remote_model_id, remote_variant_id,
  model_url, title, designer, designer_url, licence_code, licence_url, remote_updated_at,
  imported_at)`; index on (site, remote_model_id, remote_variant_id).
- Server routes `/api/models-web/…`: `sites`, `home/:site`, `categories/:site`, `search/:site`,
  `model/:site/:id`, `reviews/:site/:id`, `resolve-url`, `img`, `import` (POST, returns a job
  id; progress over the existing event stream), `health`.
- Tokens: read from the Bambu Cloud account store; never sent to the frontend.
- Tests: recorded JSON fixtures per endpoint (scrubbed), a fake HTTP server for adapters,
  importer tests on the existing Library store; no live calls in CI.

## 5. Build order
1. **Probe** (read-only, owner's machine): hit every endpoint above with and without the
   owner's Bambu token (from the existing account), save scrubbed responses to
   `fixtures/models-web/`, report which MakerWorld download shape works, Printables feed/sort/
   file-type queries, user-agent needs, and 3MF profile contents. Download exactly one small
   model from each site. Write `docs/models-web-probe.md`.
2. Core: trait, http client with cache + limiter, both adapters read-only (home, search,
   detail), licence table, image proxy. Tests on fixtures.
3. Importer + `library_source` + Library Source section + "In Library" badges.
4. UI: Models tab after the mock (doc 25) is agreed. Phone layout in the same PR.
5. MakerWorld sign-in hand-off (W6), Import & slice (W5), paste-a-link (W7).
6. Later list (W11).

## 6. Risks
- Unofficial APIs; MakerWorld already changed its download path once (shape A vs B).
  Mitigation: adapters isolated, fixtures, health check, graceful "open the site" fallback.
- Bambu account bans for odd traffic: keep request rates human-like, download only on click.
- Licence data is what the uploader declared; the site page is the authority (say so in the
  licence card).
- Cloudflare in front of makerworld.com: use `api.bambulab.com` where possible.

## 7. Open questions for the owner
1. ~~Library tabs (Files | Models) or Models as its own rail section?~~ Decided 2026-12-17:
   its own main section, below Library (W1).
2. Import folder `Library/Models/<Site>/<Title>/` OK, or one flat "Downloads" folder?
3. ~~Which Bambu account downloads?~~ Decided 2026-12-17: own account first, else the
   admin-designated MakerWorld default (W6a).
4. "Both sites" mixed search in v1, or one site at a time first?
