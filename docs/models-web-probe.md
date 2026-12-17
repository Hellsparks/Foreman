# Models web probe (doc 24 §5.1), 2026-12-17

Read-only probe of MakerWorld and Printables from the dev machine (Norway, `x-bbl-client-country: NO`).
User agent everywhere: `Foreman/0.1.0` (no browser UA, no slicer UA). At most one request per
1.1 s, no loops. One model downloaded (MakerWorld); Printables download is blocked (below).

Tools: `crates/foreman-core/examples/models_web_probe.rs` (MakerWorld download shapes; opens a
Bambu Cloud account token from the Foreman DB read-only through `SecretBox`, prints status codes,
JSON keys and scalar fields, never the token or a signed query string) and plain `curl` for the
public endpoints. Scrubbed responses: `crates/foreman-core/src/models_web/fixtures/` (committed,
used by the tests; the repo's `/fixtures/` folder is gitignored, so CI could not see them there).

Run it again:

```
cargo run -p foreman-core --example models_web_probe -- <data_dir> <bambu_account_id> <design_id>
```

## MakerWorld

| Call | Host | Result |
|---|---|---|
| `GET /v1/search-service/homepage/nav` | api.bambulab.com | 200 JSON `{navs[{name,key,type}], following}`. Keys: `Trending`, `Foryou`, `Following` (type 3, needs login), seasonal `CRT…:PLM…`, `category_<id>` |
| `GET /v1/search-service/select/design2?keyword=&limit=&offset=&orderBy=` | api.bambulab.com and makerworld.com | 200, identical bodies. `{total, hits[design]}` |
| `GET /v1/search-service/select/design/nav2?navKey=Trending&limit=&seed=` | api.bambulab.com | 200 `{hasMore, seed, hits[{type, design}]}`; `type 0` = a design, paged by `seed` |
| `GET /v1/design-service/design/<id>` | both | 200, 137 KB for a 10-profile model. `modelId` (`US5ed3…`), `license`, `licenseDescriptionInfo{title,content}`, `categories[{id,name}]`, `designExtension.design_pictures[{url}]`, `instances[]`, `defaultInstanceId`, `summary` (HTML), `updateTime` |
| `GET /v1/design-service/design/<id>/instances` | api.bambulab.com | 200 `{total, hits[]}` with a lighter instance shape; the detail's `instances` is richer, so the adapter uses that |
| `GET /v1/comment-service/commentandrating?designId=&type=2&offset=&limit=` | api.bambulab.com | 200 `{total, ratingCount, hits[{type:2, ratingItem{score, instanceId, content, images[], successPrinted, creator{name,avatar}, instInfo{title, profileId}}}]}` |
| `/en/3d-models` page (`__NEXT_DATA__` category tree) | makerworld.com | **403 Cloudflare challenge** ("Just a moment…") with the Foreman UA. Not worked around. The category tree is shipped as a snapshot (Royrdan's 2026-11-25 tree, MIT) and refreshed from `homepage/nav` (top-level categories) |

Instance (print profile) fields used: `id`, `profileId`, `title`, `cover`, `isDefault`, `needAms`,
`materialCnt`, `downloadCount`, `printCount`, `score` (0–1), `ratingCount`, `prediction` (s),
`weight` (g), `instanceFilaments[{type,color,usedG}]`,
`extention.modelInfo.{compatibility{devModelName,devProductName,nozzleDiameter}, otherCompatibility[], plates[{index,name,thumbnail.url,prediction,weight,filaments[]}], f3mf.size}`.
Printer codes seen: N1 A1 mini, N2S A1, C11 P1P, C12 P1S, BL-P001 X1C, BL-P002 X1, C13 X1E,
O1D H2D, O1E H2D Pro, O1S H2S, N7 P2S, O1C2 H2C, N6 X2D, N9 A2L, N10 H3C, N11 P3C.

### Download (design 438261 "Cable clips", default profile 343656 / profileId 70192642)

| Shape | Signed out | With the account's Bearer token |
|---|---|---|
| **A** `GET makerworld.com/api/v1/design-service/instance/<instanceId>/f3mf?type=download` | 403 `{code:1, error:"Please log in to download models."}` | **200 `{name, url, highCompression}`**; `url` = `makerworld.bblmw.com/makerworld/model/<modelId>/<profileId>/instance/<uuid>.3mf?<91-char signed query>` |
| **B** `GET api.bambulab.com/v1/iot-service/api/user/profile/<profileId>?model_id=<modelId>` | 401 `{code:4, error:"Please login."}` | 200 with `url: ""` (no link), plus `filename`, `md5`, `name`, `status`, `update_time` and `context` (plates, per-plate signed `gcode`/`thumbnail` URLs, materials, compatibility) |

**Shape A works and is the download path.** Shape B is not dead but gives no 3MF link for this
profile; it is kept as a metadata source only (not used in v1). The 3MF fetched through A:
815 445 bytes (= `f3mf.size` in the detail), a zip with `Metadata/slice_info.config`,
`project_settings.config`, plate PNGs and `Auxiliaries/` pictures: a Bambu project 3MF, not a
sliced G-code 3MF. B's `md5` did not match this file (B describes an older revision), so the
importer does not verify against it.

Daily download limit (W12): no response header or field carries a count or a limit (only
`x-bbl-client-country`). No refusal was provoked (one download only), so the refusal shape is
unknown; forum reports say HTTP 418 or a captcha page. The importer treats 418, 429, and a 403
whose body mentions captcha/limit as "limit reached".

### The account's own lists (probe 2, 2026-12-17)

`cargo run -p foreman-core --example models_web_probe_mine -- <data_dir> <account_id>`: GETs
only, one a second, page size 5, on `api.bambulab.com/v1/design-service/` (endpoints from
orca-makerworld-tab). Every one needs the token:

| List | Path | Signed out | With the token |
|---|---|---|---|
| Collections ("Saved") | `my/favorites/listlite?limit&offset` | 401 | 200 `{total, default, hits[{id, title, status 1 private / 2 public, isDefault, designCnt, designCover[4]}], download, printLater}` |
| One collection's models | `favorites/<id>/designs?limit&offset` | 403 (private collection) | 200 `{total, hits[design]}` |
| Liked | `my/design/like?limit&offset` | 401 | 200 `{total, hiddenCnt, hits[design]}` |
| Downloaded (history) | `my/favorites/download/designs?limit&offset` | 401 | 200 `{total, hits[design]}` |

`design` hits have the same shape as search hits (the card parser reads them as is), plus
`hasLike` / `hasCollect`. They also carry `preset.file.url`; Foreman never uses it (downloads
go through shape A, counted against the daily limit). Fixtures `mw_my_*.json` keep 2 public
models each and no personal ids, collection titles or links. Writes (save to a collection,
like) were not tried.

### Images

`makerworld.bblmw.com` covers are full-size (3.1 MB, `application/octet-stream`). The CDN takes
Aliyun OSS processing: `?x-oss-process=image/resize,w_400/format,webp` → 10 KB `image/webp`.
Avatars on `public-cdn.bblmw.com`.

## Printables

`POST https://api.printables.com/graphql/` with the Foreman UA: 200 for every query. Introspection
is disabled (400). The website (`www.printables.com`) answers **403 Cloudflare challenge**, so its
JS bundles could not be read; the query shapes come from public open-source clients that copied
them from the site (Thingport `backend/src/providers/printables/api.ts`, UnifiedPrintApi
`PrintablesApi.cs`, model-search-mcp `src/sites/printables.ts`) and were confirmed live here.

| Query | Result |
|---|---|
| `searchPrints2(query, printType: print, limit, offset, ordering: SearchChoicesEnum)` | 200 `{totalCount, items[]}`. Orderings (each confirmed live): `best_match`, `latest`, `popular`, `rating`, `makes_count` |
| `morePrints(limit, cursor, ordering: String, categoryId, featured, publishedDateLimitDays)` | 200 `{cursor, items[]}` (base64 cursor). Orderings: `trending`, `-first_publish`, `-likes_count`, `-likes_count_7_days`, `-download_count`, `-download_count_7_days`, `-makes_count`, `random` (confirmed live: `trending`, `-first_publish`, `-likes_count`, `-download_count_7_days`, `-makes_count`) |
| `prints(limit, offset, ordering: "-date_published", featuredNow: true)` | Featured feed (from UnifiedPrintApi; not hit live) |
| `categories { id name path { id name } }` | 200, 89 categories; the tree comes from `path` |
| `print(id) { … stls gcodes slas otherFiles downloadPacks license{id name abbreviation content} … }` | 200. **3MF files are listed under `stls`** (e.g. `arc.3mf`), next to `.stl` and `.f3d`; `filesType` is a summary (`GCODE`, …) |
| `getDownloadLink(id, printId, fileType: stl, source: model_detail)` and the newer `getDownloadLink(printId, source, files: [{fileType, ids}])` | **200 `{ok:false, errors:[{messages:["turnstile_verification_failed"]}]}`** |

`DownloadFileTypeEnum` values: `stl` (also covers 3MF/F3D model files), `gcode`, `sla`, `other`,
`pack` (from the clients; `threemf` is rejected: "does not exist in 'DownloadFileTypeEnum'").

**Printables download is blocked signed out.** The download mutation now needs a Cloudflare
Turnstile token (made only by a browser) or a signed-in Printables user's Bearer token. Not
worked around. Browsing (feeds, search, categories, detail, images) works without login. No
Printables model was downloaded. Options for the owner: (1) a Printables sign-in in Foreman
(Prusa account; its login page is likely behind the same challenge, so probably a pasted token),
(2) Printables stays browse-only with "Open on Printables" for the download. The adapter takes an
optional Printables token and otherwise returns "Printables needs sign-in".

Images: `https://media.printables.com/<filePath>` (full size, 2.4 MB PNG). Thumbnails:
`https://media.printables.com/<dir>/thumbs/inside/320x240/png/<file>` → 150 KB.

## User agent

Neither API needed a browser user agent. Both websites (HTML) answer a Cloudflare challenge to
`Foreman/…`; we only use the APIs and image CDNs.
