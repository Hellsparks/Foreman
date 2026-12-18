//! Printables adapter: the public GraphQL API at `api.printables.com/graphql/`.
//!
//! The website is behind a browser check, so its bundles could not be read; the queries
//! are the ones public clients copied from the site, each confirmed live by the probe
//! (`docs/models-web-probe.md`). Browsing needs no account. Downloads go through the
//! `getDownloadLink` mutation, which (since the probe) needs a Cloudflare Turnstile token
//! from a browser or a signed-in user's token: signed out, Import reports
//! [`WebError::NeedsSignIn`] and the UI offers "Open on Printables".

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{
    count,
    http::{ttl, WebClient},
    id_of, licence, text, Auth, Category, Designer, FeedRow, FileVariant, ModelCard, ModelDetail,
    ModelPage, ModelSource, ParsedModelUrl, RemoteFile, ReviewPage, SearchQuery, Site, SiteInfo,
    SortOption, Variant, WebError,
};

const PAGE: u32 = 24;
const MEDIA: &str = "https://media.printables.com";
const SITE: &str = "https://www.printables.com";

/// Home rows: `morePrints` orderings confirmed live by the probe.
const FEEDS: &[(&str, &str)] = &[
    ("trending", "Trending"),
    ("-download_count_7_days", "Popular this week"),
    ("-first_publish", "New"),
    ("-likes_count", "Most liked"),
    ("-makes_count", "Most made"),
];

/// `SearchChoicesEnum` values, each confirmed live.
const SORTS: &[(&str, &str)] = &[
    ("best_match", "Best match"),
    ("popular", "Popular"),
    ("latest", "Newest"),
    ("rating", "Best rated"),
    ("makes_count", "Most made"),
];

/// The file lists of a print and the `DownloadFileTypeEnum` each one downloads as.
/// 3MF and STEP model files are in `stls`.
const FILE_LISTS: &[(&str, &str)] = &[
    ("stls", "stl"),
    ("gcodes", "gcode"),
    ("slas", "sla"),
    ("otherFiles", "other"),
];

const CARD_FIELDS: &str = "id name slug likesCount downloadCount makesCount datePublished premium price nsfw \
    image { filePath } user { id handle publicUsername avatarFilePath } license { id name abbreviation }";

const SEARCH: &str = "query PrintablesSearch($q: String!, $limit: Int, $offset: Int, $ordering: SearchChoicesEnum, \
    $categoryId: ID, $days: Int) { result: searchPrints2(query: $q, printType: print, limit: $limit, offset: $offset, \
    ordering: $ordering, categoryId: $categoryId, publishedDateLimitDays: $days) { totalCount items { CARD } } }";

const FEED: &str = "query PrintablesFeed($limit: Int!, $cursor: String, $ordering: String, $categoryId: ID, \
    $days: Int) { morePrints(limit: $limit, cursor: $cursor, ordering: $ordering, categoryId: $categoryId, \
    publishedDateLimitDays: $days) { cursor items { CARD } } }";

const CATEGORIES: &str = "query PrintablesCategories { categories { id name path { id name } } }";

const DETAIL: &str = "query PrintablesDetail($id: ID!) { print(id: $id) { CARD description summary modified \
    filesType tags { name } images { filePath } category { id path { id name } } \
    license { id name abbreviation content disallowRemixing } commentCount \
    stls { id name folder fileSize } gcodes { id name folder fileSize } slas { id name folder fileSize } \
    otherFiles { id name folder fileSize } } }";

const DOWNLOAD: &str = "mutation PrintablesDownload($printId: ID!, $files: [DownloadFileInput!]) { \
    getDownloadLink(printId: $printId, source: model_detail, files: $files) { ok errors { field messages code } \
    output { files { id link fileType } } } }";

/// The signed-in user (doc 24 W6b probe: signed out and with a bad token the API answers
/// HTTP 401 `user_is_not_authenticated` / `Token is invalid`).
const ME: &str = "query PrintablesMe { me { id } }";

/// The cookie printables.com keeps its API sign-in in (the desktop sign-in window reads
/// it). Thingport's Printables manifest names the same cookie.
pub const SIGN_IN_COOKIE: &str = "auth.access_token";

/// The bare token from what the cookie or a paste holds: percent-decoded, without a
/// `Bearer ` prefix, trimmed. `None` when nothing is left or it holds whitespace inside.
pub fn clean_token(raw: &str) -> Option<String> {
    let decoded = percent_decode(raw.trim())?;
    let t = decoded.trim();
    let t = t
        .strip_prefix("Bearer ")
        .or_else(|| t.strip_prefix("bearer "))
        .unwrap_or(t)
        .trim()
        .trim_matches('"');
    (!t.is_empty() && !t.chars().any(char::is_whitespace)).then(|| t.to_owned())
}

/// `%XX` → byte (cookie values are percent-encoded); `None` if not UTF-8 after.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' {
            if let (Some(h), Some(l)) = (
                b.get(i + 1).copied().and_then(hex),
                b.get(i + 2).copied().and_then(hex),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// When the token expires, if it is a JWT with an `exp` claim (read, not verified:
/// only to show "expires" and to stop using it in time).
pub fn token_expiry(token: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    chrono::DateTime::from_timestamp(claims["exp"].as_i64()?, 0)
}

pub struct Printables {
    web: WebClient,
    endpoint: String,
}

fn shape(detail: &str) -> WebError {
    WebError::Shape {
        site: "Printables",
        detail: detail.into(),
    }
}

fn media(path: &Value) -> Option<String> {
    text(path).map(|p| format!("{MEDIA}/{}", p.trim_start_matches('/')))
}

/// Printables answers GraphQL errors with HTTP 200 or 400 and an `errors` list.
fn data(v: Value) -> Result<Value, WebError> {
    if let Some(e) = v["errors"].as_array().and_then(|a| a.first()) {
        return Err(shape(
            &text(&e["message"]).unwrap_or_else(|| "GraphQL error".into()),
        ));
    }
    match v.get("data") {
        Some(d) if !d.is_null() => Ok(d.clone()),
        _ => Err(shape("answer has no data")),
    }
}

impl Printables {
    pub fn new(web: WebClient) -> Self {
        Self {
            web,
            endpoint: "https://api.printables.com/graphql/".into(),
        }
    }

    /// Send queries to a fake server (tests).
    pub fn with_endpoint(web: WebClient, endpoint: &str) -> Self {
        Self {
            web,
            endpoint: endpoint.to_owned(),
        }
    }

    /// Is this a working Printables sign-in? One `me` query with it. `TokenRejected` when
    /// Printables refuses it; other errors mean Printables could not be asked.
    pub async fn check_token(&self, token: &crate::bambu_cloud::Token) -> Result<(), WebError> {
        let body = json!({ "query": ME, "variables": {} });
        match self
            .web
            .post_json(&self.endpoint, &body, None, Some(token.expose()))
            .await
        {
            Ok(v) if v["data"]["me"].is_object() => Ok(()),
            Ok(v) if v["data"]["me"].is_null() && v["errors"].is_array() => Err(
                WebError::TokenRejected("Printables does not know this sign-in".into()),
            ),
            Ok(_) => Err(shape("the sign-in check answered without a user")),
            Err(e) => Err(e),
        }
    }

    async fn query(
        &self,
        q: &str,
        vars: Value,
        cache: Option<std::time::Duration>,
    ) -> Result<Value, WebError> {
        let body = json!({ "query": q.replace("CARD", CARD_FIELDS), "variables": vars });
        let v = match self.web.post_json(&self.endpoint, &body, cache, None).await {
            Ok(v) => v,
            // A GraphQL validation error comes back as HTTP 400 with a JSON body.
            Err(WebError::Unreachable(m)) if m.contains("HTTP 400") => {
                return Err(shape(
                    "the API refused the query (HTTP 400); its schema may have changed",
                ));
            }
            Err(e) => return Err(e),
        };
        data(v)
    }

    fn card(&self, p: &Value) -> Option<ModelCard> {
        let id = id_of(&p["id"])?;
        let slug = text(&p["slug"]);
        let u = &p["user"];
        let handle = text(&u["handle"]);
        Some(ModelCard {
            site: Site::Printables,
            url: match slug {
                Some(s) => format!("{SITE}/model/{id}-{s}"),
                None => format!("{SITE}/model/{id}"),
            },
            title: text(&p["name"]).unwrap_or_default(),
            cover: media(&p["image"]["filePath"]),
            designer: Designer {
                name: text(&u["publicUsername"])
                    .or_else(|| handle.clone())
                    .unwrap_or_default(),
                id: id_of(&u["id"]),
                url: handle.map(|h| format!("{SITE}/@{h}")),
                avatar: media(&u["avatarFilePath"]),
            },
            licence: text(&p["license"]["abbreviation"]).or_else(|| text(&p["license"]["name"])),
            downloads: count(&p["downloadCount"]),
            likes: count(&p["likesCount"]),
            prints: count(&p["makesCount"]),
            published_at: text(&p["datePublished"]),
            nsfw: p["nsfw"].as_bool().unwrap_or(false),
            paid: p["premium"].as_bool().unwrap_or(false)
                || super::num(&p["price"]).is_some_and(|x| x > 0.0),
            in_library: false,
            id,
        })
    }

    fn cards(&self, items: &Value) -> Vec<ModelCard> {
        items
            .as_array()
            .map(|a| a.iter().filter_map(|p| self.card(p)).collect())
            .unwrap_or_default()
    }

    fn parse_detail(&self, p: &Value) -> Result<ModelDetail, WebError> {
        let card = self
            .card(p)
            .ok_or_else(|| shape("model detail has no id"))?;
        let mut files = Vec::new();
        for (list, file_type) in FILE_LISTS {
            if let Some(a) = p[*list].as_array() {
                for f in a {
                    let Some(fid) = id_of(&f["id"]) else { continue };
                    files.push(Variant::File(FileVariant {
                        id: format!("{file_type}:{fid}"),
                        name: text(&f["name"]).unwrap_or_else(|| fid.clone()),
                        file_type: (*file_type).into(),
                        folder: text(&f["folder"]),
                        size_bytes: count(&f["fileSize"]),
                        imported_at: None,
                    }));
                }
            }
        }
        let mut images: Vec<String> = p["images"]
            .as_array()
            .map(|a| a.iter().filter_map(|i| media(&i["filePath"])).collect())
            .unwrap_or_default();
        if images.is_empty() {
            images.extend(card.cover.clone());
        }
        let lic = card
            .licence
            .as_deref()
            .and_then(licence::lookup)
            .map(|mut l| {
                // A licence that forbids remixes says so explicitly on Printables.
                if p["license"]["disallowRemixing"].as_bool() == Some(true) {
                    l.remix = Some(false);
                }
                l
            });
        Ok(ModelDetail {
            model_id: None,
            description_html: text(&p["description"])
                .or_else(|| text(&p["summary"]))
                .unwrap_or_default(),
            images,
            tags: p["tags"]
                .as_array()
                .map(|a| a.iter().filter_map(|t| text(&t["name"])).collect())
                .unwrap_or_default(),
            categories: p["category"]["path"]
                .as_array()
                .map(|a| a.iter().filter_map(|c| text(&c["name"])).collect())
                .unwrap_or_default(),
            licence: lic,
            updated_at: text(&p["modified"]),
            default_variant: None,
            variants: files,
            review_count: count(&p["commentCount"]),
            card,
        })
    }
}

/// `stl:123` → (`stl`, `123`).
fn split_variant(id: &str) -> Result<(&str, &str), WebError> {
    let (t, f) = id
        .split_once(':')
        .ok_or_else(|| WebError::Invalid(format!("not a Printables file id: {id}")))?;
    if !FILE_LISTS.iter().any(|(_, ft)| *ft == t)
        || f.is_empty()
        || !f.chars().all(|c| c.is_ascii_digit())
    {
        return Err(WebError::Invalid(format!("not a Printables file id: {id}")));
    }
    Ok((t, f))
}

fn numeric(id: &str) -> Result<&str, WebError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(WebError::Invalid(format!(
            "not a Printables model id: {id}"
        )));
    }
    Ok(id)
}

#[async_trait]
impl ModelSource for Printables {
    fn site(&self) -> Site {
        Site::Printables
    }

    fn info(&self) -> SiteInfo {
        SiteInfo {
            site: Site::Printables,
            label: "Printables".into(),
            home_url: SITE.into(),
            search_sorts: SORTS
                .iter()
                .map(|(k, l)| SortOption {
                    key: (*k).into(),
                    label: (*l).into(),
                })
                .collect(),
            // The API filters by licence id, not code; not offered until the ids are known.
            licences: Vec::new(),
            download_needs_account: true,
        }
    }

    async fn home(&self) -> Result<Vec<FeedRow>, WebError> {
        Ok(FEEDS
            .iter()
            .map(|(k, t)| FeedRow {
                key: (*k).into(),
                title: (*t).into(),
            })
            .collect())
    }

    async fn feed(&self, key: &str, cursor: Option<&str>) -> Result<ModelPage, WebError> {
        if !FEEDS.iter().any(|(k, _)| *k == key) {
            return Err(WebError::Invalid(format!(
                "unknown Printables feed '{key}'"
            )));
        }
        let d = self
            .query(
                FEED,
                json!({ "limit": PAGE, "cursor": cursor, "ordering": key }),
                Some(ttl::FEED),
            )
            .await?;
        let m = &d["morePrints"];
        let items = self.cards(&m["items"]);
        let next = text(&m["cursor"]).filter(|_| !items.is_empty());
        Ok(ModelPage {
            items,
            next,
            total: None,
        })
    }

    async fn categories(&self) -> Result<Vec<Category>, WebError> {
        let d = self
            .query(CATEGORIES, json!({}), Some(ttl::CATEGORIES))
            .await?;
        let all = d["categories"]
            .as_array()
            .ok_or_else(|| shape("no categories"))?;
        let mut top: Vec<Category> = Vec::new();
        for c in all {
            let path = c["path"].as_array().cloned().unwrap_or_default();
            if path.len() <= 1 {
                if let (Some(id), Some(name)) = (id_of(&c["id"]), text(&c["name"])) {
                    top.push(Category {
                        id,
                        name,
                        children: Vec::new(),
                    });
                }
            }
        }
        for c in all {
            let path = c["path"].as_array().cloned().unwrap_or_default();
            if path.len() == 2 {
                let parent = id_of(&path[0]["id"]);
                if let (Some(p), Some(id), Some(name)) = (
                    top.iter_mut().find(|t| Some(&t.id) == parent.as_ref()),
                    id_of(&c["id"]),
                    text(&c["name"]),
                ) {
                    p.children.push(Category {
                        id,
                        name,
                        children: Vec::new(),
                    });
                }
            }
        }
        Ok(top)
    }

    async fn search(&self, q: &SearchQuery) -> Result<ModelPage, WebError> {
        let category = q
            .category
            .as_deref()
            .filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_digit()));
        let query = q.query.trim();
        if query.is_empty() {
            // Browsing a category: the feed query with that category.
            let sort = q
                .sort
                .as_deref()
                .filter(|s| FEEDS.iter().any(|(k, _)| k == s))
                .unwrap_or("trending");
            let d = self
                .query(
                    FEED,
                    json!({ "limit": PAGE, "cursor": q.cursor, "ordering": sort,
                            "categoryId": category, "days": q.days }),
                    Some(ttl::FEED),
                )
                .await?;
            let items = self.cards(&d["morePrints"]["items"]);
            let next = text(&d["morePrints"]["cursor"]).filter(|_| !items.is_empty());
            return Ok(ModelPage {
                items,
                next,
                total: None,
            });
        }
        let offset: u64 = q
            .cursor
            .as_deref()
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let sort = q
            .sort
            .as_deref()
            .filter(|s| SORTS.iter().any(|(k, _)| k == s))
            .unwrap_or("best_match");
        let d = self
            .query(
                SEARCH,
                json!({ "q": query, "limit": PAGE, "offset": offset, "ordering": sort,
                        "categoryId": category, "days": q.days }),
                Some(ttl::FEED),
            )
            .await?;
        let r = &d["result"];
        let raw = r["items"].as_array().map_or(0, Vec::len) as u64;
        let total = count(&r["totalCount"]);
        let next = offset + raw;
        Ok(ModelPage {
            items: self.cards(&r["items"]),
            next: (raw > 0 && next < total.unwrap_or(0)).then(|| next.to_string()),
            total,
        })
    }

    async fn detail(&self, id: &str) -> Result<ModelDetail, WebError> {
        let id = numeric(id)?;
        let d = self
            .query(DETAIL, json!({ "id": id }), Some(ttl::DETAIL))
            .await?;
        if d["print"].is_null() {
            return Err(WebError::NotFound(format!(
                "Printables model {id} not found"
            )));
        }
        self.parse_detail(&d["print"])
    }

    async fn reviews(&self, _id: &str, _cursor: Option<&str>) -> Result<ReviewPage, WebError> {
        // Printables has comments, not print reviews tied to a profile; not shown in v1.
        Ok(ReviewPage::default())
    }

    async fn resolve_download(
        &self,
        id: &str,
        variant_ids: &[String],
        auth: Auth<'_>,
    ) -> Result<Vec<RemoteFile>, WebError> {
        let id = numeric(id)?;
        let detail = self.detail(id).await?;
        let mut by_type: Vec<(String, Vec<String>)> = Vec::new();
        for v in variant_ids {
            let (t, f) = split_variant(v)?;
            match by_type.iter_mut().find(|(ty, _)| ty == t) {
                Some((_, ids)) => ids.push(f.to_owned()),
                None => by_type.push((t.to_owned(), vec![f.to_owned()])),
            }
        }
        let files: Vec<Value> = by_type
            .iter()
            .map(|(t, ids)| json!({ "fileType": t, "ids": ids }))
            .collect();
        let body = json!({ "query": DOWNLOAD, "variables": { "printId": id, "files": files } });
        let v = self
            .web
            .post_json(&self.endpoint, &body, None, auth.map(|t| t.expose()))
            .await?;
        let d = data(v)?;
        let r = &d["getDownloadLink"];
        if r["ok"].as_bool() != Some(true) {
            let msgs: Vec<String> = r["errors"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .flat_map(|e| e["messages"].as_array().cloned().unwrap_or_default())
                        .filter_map(|m| text(&m))
                        .collect()
                })
                .unwrap_or_default();
            if msgs.iter().any(|m| m.contains("turnstile")) {
                return Err(if auth.is_none() {
                    WebError::NeedsSignIn(
                        "Printables lets only a signed-in account or a browser download files; open the model on Printables".into(),
                    )
                } else {
                    WebError::Challenge(
                        "Printables asked for a browser check; open the model on Printables".into(),
                    )
                });
            }
            return Err(WebError::Unreachable(format!(
                "Printables refused the download: {}",
                if msgs.is_empty() {
                    "no reason given".into()
                } else {
                    msgs.join(", ")
                }
            )));
        }
        let answered = r["output"]["files"]
            .as_array()
            .ok_or_else(|| shape("download answer has no files"))?;
        let mut out = Vec::new();
        for f in answered {
            let (Some(fid), Some(link)) = (id_of(&f["id"]), text(&f["link"])) else {
                continue;
            };
            let t = text(&f["fileType"]).map(|t| t.to_ascii_lowercase());
            let variant = detail.variants.iter().find_map(|v| match v {
                Variant::File(fv)
                    if fv.id.ends_with(&format!(":{fid}"))
                        && t.as_deref().is_none_or(|t| fv.file_type == t) =>
                {
                    Some(fv)
                }
                _ => None,
            });
            out.push(RemoteFile {
                variant_id: variant.map_or_else(
                    || format!("{}:{fid}", t.as_deref().unwrap_or("stl")),
                    |v| v.id.clone(),
                ),
                url: link,
                file_name: variant.map_or_else(|| fid.clone(), |v| v.name.clone()),
                size: variant.and_then(|v| v.size_bytes),
            });
        }
        if out.is_empty() {
            return Err(shape("download answer named no files"));
        }
        Ok(out)
    }

    fn parse_url(&self, url: &str) -> Option<ParsedModelUrl> {
        if Site::of_url(url)? != Site::Printables {
            return None;
        }
        let u = url::Url::parse(url.trim()).ok()?;
        let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
        let at = segs.iter().position(|s| *s == "model")?;
        let id: String = segs
            .get(at + 1)?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        (!id.is_empty()).then_some(ParsedModelUrl {
            site: Site::Printables,
            model_id: id,
            profile_id: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models_web::test_server::FakeSite;

    fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/models_web/fixtures")
            .join(name);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    async fn fake() -> (FakeSite, Printables) {
        let site = FakeSite::start(&[
            ("/graphql/#PrintablesSearch", fixture("pr_search.json")),
            ("/graphql/#PrintablesFeed", fixture("pr_feed.json")),
            (
                "/graphql/#PrintablesCategories",
                fixture("pr_categories.json"),
            ),
            ("/graphql/#PrintablesDetail", fixture("pr_detail.json")),
            (
                "/graphql/#PrintablesDownload",
                fixture("pr_download_turnstile.json"),
            ),
        ])
        .await;
        let p = Printables::with_endpoint(
            WebClient::new().expect("client").without_gap(),
            &format!("{}/graphql/", site.base),
        );
        (site, p)
    }

    #[tokio::test]
    async fn search_and_feed() {
        let (site, p) = fake().await;
        let page = p
            .search(&SearchQuery {
                query: "cable clip".into(),
                ..Default::default()
            })
            .await
            .expect("search");
        assert_eq!(page.items.len(), 3);
        let c = &page.items[0];
        assert_eq!(c.id, "359285");
        assert_eq!(
            c.url,
            "https://www.printables.com/model/359285-klamma-locking-cable-clip"
        );
        assert!(c
            .cover
            .as_deref()
            .is_some_and(|u| u.starts_with("https://media.printables.com/media/prints/")));
        assert_eq!(
            c.designer.url.as_deref(),
            Some("https://www.printables.com/@bequ3")
        );
        assert_eq!(page.next.as_deref(), Some("3"));
        assert!(site.last_body("/graphql/").contains("best_match"));

        let feed = p.feed("trending", None).await.expect("feed");
        assert_eq!(feed.items.len(), 3);
        assert_eq!(feed.items[0].licence.as_deref(), Some("CC-BY-NC-SA"));
        assert!(feed.next.is_some());
        assert!(p.feed("nope", None).await.is_err());
    }

    #[tokio::test]
    async fn categories_make_a_tree() {
        let (_site, p) = fake().await;
        let cats = p.categories().await.expect("categories");
        let printers = cats.iter().find(|c| c.id == "1").expect("3D Printers");
        assert!(printers
            .children
            .iter()
            .any(|c| c.name == "Prusa Parts & Upgrades"));
        assert!(
            cats.len() < 30,
            "only top levels at the top: {}",
            cats.len()
        );
    }

    #[tokio::test]
    async fn detail_lists_files_by_type() {
        let (_site, p) = fake().await;
        let d = p.detail("359285").await.expect("detail");
        assert_eq!(
            d.licence.as_ref().map(|l| l.code.as_str()),
            Some("CC-BY-SA")
        );
        let stl = d
            .variants
            .iter()
            .find(|v| v.title() == "klamma-cable-clip-small.stl")
            .expect("stl file");
        assert!(stl.id().starts_with("stl:"));
        assert!(d.variants.iter().any(|v| v.id().starts_with("gcode:")));
        assert!(p.detail("1; drop").await.is_err());
    }

    #[tokio::test]
    async fn a_hand_downloaded_file_finds_its_model_file() {
        use crate::models_web::import::variant_for_file;
        let (_site, p) = fake().await;
        let d = p.detail("359285").await.expect("detail");
        let small = d
            .variants
            .iter()
            .find(|v| v.title() == "klamma-cable-clip-small.stl")
            .expect("stl file");
        assert_eq!(
            variant_for_file(&d, "KLAMMA-cable-clip-small.STL", None),
            small.id()
        );
        assert_eq!(
            variant_for_file(&d, "something-else.stl", None),
            "upload:something-else.stl"
        );
    }

    #[test]
    fn a_download_all_zip_is_unpacked_safely() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().expect("tmp");
        let zip_path = dir.path().join("all.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).expect("zip"));
            let o = zip::write::SimpleFileOptions::default();
            z.add_directory("files/", o).expect("dir");
            z.start_file("files/clip.stl", o).expect("f");
            z.write_all(b"solid a\nendsolid a\n").expect("w");
            z.start_file("../../evil.3mf", o).expect("f");
            z.write_all(b"PK").expect("w");
            z.start_file("__MACOSX/files/._clip.stl", o).expect("f");
            z.write_all(b"junk").expect("w");
            z.start_file("files/.DS_Store", o).expect("f");
            z.write_all(b"junk").expect("w");
            z.finish().expect("finish");
        }
        let out = crate::models_web::import::unpack_zip(&zip_path, dir.path()).expect("unpack");
        let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["clip.stl", "evil.3mf"]);
        for (_, p) in &out {
            assert_eq!(
                p.parent(),
                Some(dir.path()),
                "temp files stay in the folder"
            );
        }
        assert_eq!(
            std::fs::read(&out[0].1).expect("read"),
            b"solid a\nendsolid a\n"
        );
        assert!(
            crate::models_web::import::unpack_zip(&dir.path().join("none.zip"), dir.path())
                .is_err()
        );
    }

    #[tokio::test]
    async fn signed_out_download_needs_an_account() {
        let (_site, p) = fake().await;
        let d = p.detail("359285").await.expect("detail");
        let vid = d.variants[0].id().to_owned();
        let e = p
            .resolve_download("359285", &[vid], None)
            .await
            .expect_err("turnstile");
        assert!(matches!(e, WebError::NeedsSignIn(_)), "{e:?}");
        assert!(p
            .resolve_download("359285", &["exe:1".into()], None)
            .await
            .is_err());
    }

    #[test]
    fn urls_parse() {
        let p = Printables::new(WebClient::new().expect("client"));
        assert_eq!(
            p.parse_url("https://www.printables.com/model/359285-klamma-locking-cable-clip/files")
                .map(|u| u.model_id),
            Some("359285".into())
        );
        assert_eq!(
            p.parse_url("https://printables.com/de/model/12")
                .map(|u| u.model_id),
            Some("12".into())
        );
        assert!(p.parse_url("https://www.printables.com/@bequ3").is_none());
    }

    #[test]
    fn tokens_are_cleaned_from_cookies_and_pastes() {
        assert_eq!(
            clean_token("Bearer%20abc.def.ghi").as_deref(),
            Some("abc.def.ghi")
        );
        assert_eq!(clean_token("  bearer abc \n").as_deref(), Some("abc"));
        assert_eq!(clean_token("\"abc\"").as_deref(), Some("abc"));
        assert_eq!(clean_token("abc%2"), Some("abc%2".into()));
        assert_eq!(clean_token("   "), None);
        assert_eq!(clean_token("two words"), None);
    }

    #[test]
    fn expiry_comes_from_a_jwt() {
        use base64::Engine;
        let enc = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        let jwt = format!(
            "{}.{}.sig",
            enc(r#"{"alg":"RS256"}"#),
            enc(r#"{"sub":"x","exp":1797534000}"#)
        );
        assert_eq!(
            token_expiry(&jwt).map(|t| t.timestamp()),
            Some(1_797_534_000)
        );
        assert_eq!(token_expiry("opaque-token"), None);
        assert_eq!(token_expiry("a.%%%.c"), None);
    }

    #[tokio::test]
    async fn the_sign_in_check_sends_the_token() {
        use crate::bambu_cloud::Token;
        let ok = FakeSite::start(&[(
            "/graphql/#PrintablesMe",
            json!({ "data": { "me": { "id": "1" } } }),
        )])
        .await;
        let p = Printables::with_endpoint(
            WebClient::new().expect("client").without_gap(),
            &format!("{}/graphql/", ok.base),
        );
        p.check_token(&Token::new("GOOD".into()))
            .await
            .expect("accepted");
        assert_eq!(ok.last_auth("/graphql/").as_deref(), Some("Bearer GOOD"));
        let bad = FakeSite::start_with_status(&[(
            "/graphql/#PrintablesMe",
            401,
            json!("Token is invalid"),
        )])
        .await;
        let p = Printables::with_endpoint(
            WebClient::new().expect("client").without_gap(),
            &format!("{}/graphql/", bad.base),
        );
        let e = p
            .check_token(&Token::new("OLD".into()))
            .await
            .expect_err("refused");
        assert!(matches!(e, WebError::TokenRejected(_)), "{e:?}");
    }
}
