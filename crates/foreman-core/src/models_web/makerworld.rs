//! MakerWorld adapter. Shapes and the probe results: `docs/models-web-probe.md`.
//!
//! Browsing uses `api.bambulab.com` (no Cloudflare layer, same answers as makerworld.com).
//! The download is shape A, `makerworld.com/api/v1/design-service/instance/<id>/f3mf`,
//! with the Bambu Cloud account's token; it answers `{name, url}`, a signed link that
//! lives a few minutes, so it is minted only when Import is pressed.

use async_trait::async_trait;
use serde_json::Value;

use crate::bambu_cloud::Token;

use super::{
    count,
    http::{ttl, WebClient},
    id_of, licence, num, text, Auth, Category, Designer, FeedRow, FilamentUse, ModelCard,
    ModelDetail, ModelPage, ModelSource, ParsedModelUrl, PlateInfo, PrinterFit, ProfileVariant,
    RemoteFile, Review, ReviewPage, SearchQuery, Site, SiteInfo, SortOption, Variant, WebError,
};

const PAGE: u32 = 20;
/// The search API stops paging at 10 000 results.
const SEARCH_END: u64 = 10_000;

/// Category tree snapshot (makerworld.com `/en/3d-models`, 2026-11-25, as kept by
/// Royrdan/orca-makerworld-tab, MIT). The live page is behind a browser check, so the
/// snapshot is the source (top-level ids match the home navigation's `category_<id>`).
type SubCategories = &'static [(u32, &'static str)];
const CATEGORY_SNAPSHOT: &[(u32, &str, SubCategories)] = &[
    (
        900,
        "3D Printer",
        &[
            (901, "3D Printer Accessories"),
            (902, "3D Printer Parts"),
            (903, "Test Models"),
        ],
    ),
    (
        100,
        "Art",
        &[
            (101, "2D Art"),
            (103, "Coin & Badges"),
            (102, "Signs & Logos"),
            (104, "Sculptures"),
            (105, "Other Art Models"),
        ],
    ),
    (
        500,
        "Education",
        &[
            (503, "Biology"),
            (505, "Chemistry"),
            (501, "Engineering"),
            (506, "Geography"),
            (502, "Mathematics"),
            (504, "Physics & Astronomy"),
            (507, "Other Education Models"),
        ],
    ),
    (
        200,
        "Fashion",
        &[
            (201, "Bags"),
            (202, "Clothes"),
            (206, "Earrings"),
            (204, "Footwear"),
            (203, "Glasses"),
            (208, "Jewelry"),
            (205, "Rings"),
            (207, "Other Fashion Models"),
        ],
    ),
    (
        300,
        "Hobby & DIY",
        &[
            (301, "Electronics"),
            (303, "Music"),
            (304, "RC"),
            (305, "Robotics"),
            (306, "Sport & Outdoors"),
            (302, "Vehicles"),
            (307, "Other Hobby & DIY"),
        ],
    ),
    (
        400,
        "Household",
        &[
            (401, "Decor"),
            (403, "Festivities"),
            (402, "Garden"),
            (404, "Office"),
            (405, "Pets"),
            (406, "Other House Models"),
        ],
    ),
    (
        600,
        "Miniatures",
        &[
            (601, "Animals"),
            (602, "Architecture"),
            (603, "Creatures"),
            (604, "People"),
            (605, "Other Miniatures"),
        ],
    ),
    (
        1000,
        "Props & Cosplays",
        &[
            (1003, "Costumes"),
            (1001, "Masks & Helmets"),
            (1002, "Cosplay Weapons"),
            (1004, "Other Props & Cosplays"),
        ],
    ),
    (
        700,
        "Tools",
        &[
            (705, "Gadgets"),
            (703, "Hand Tools"),
            (704, "Machine Tools"),
            (702, "Measure Tools"),
            (707, "Medical Tools"),
            (701, "Organizers"),
            (706, "Other Tools"),
        ],
    ),
    (
        800,
        "Toys & Games",
        &[
            (802, "Board Games"),
            (801, "Characters"),
            (803, "Outdoor Toys"),
            (804, "Puzzles"),
            (806, "Construction Sets"),
            (805, "Other Toys & Games"),
        ],
    ),
    (
        2000,
        "Generative 3D Model",
        &[
            (2001, "Hueforge & Lithophane"),
            (2002, "Make My Sign"),
            (2003, "Make My Vase"),
            (2004, "Pixel Puzzle Maker"),
            (2005, "Relief Sculpture Maker"),
            (2006, "AI Scanner"),
            (2007, "Image to Keychain"),
            (2008, "Make My Desk Organizer"),
            (2009, "PrintMon Maker"),
            (2010, "Statue Maker"),
            (2011, "Christmas Ornament Maker"),
            (2012, "Make My Lantern"),
        ],
    ),
];

/// Home rows used when the nav call fails.
const NAV_SNAPSHOT: &[(&str, &str)] = &[
    ("Trending", "Trending"),
    ("category_400", "Household"),
    ("category_800", "Toys & Games"),
    ("category_700", "Tools"),
    ("category_300", "Hobby & DIY"),
    ("category_900", "3D Printer"),
];

const SORTS: &[(&str, &str)] = &[
    ("score", "Best match"),
    ("hotScore", "Trending"),
    ("newUploads", "Newest"),
    ("downloadCount", "Most downloaded"),
    ("likeCount", "Most liked"),
    ("boosts", "Most boosted"),
];

const LICENCES: &[&str] = &[
    "CC0",
    "BY",
    "BY-SA",
    "BY-ND",
    "BY-NC",
    "BY-NC-SA",
    "BY-NC-ND",
    "Standard Digital File License",
];

pub struct MakerWorld {
    web: WebClient,
    /// `https://api.bambulab.com/v1`
    api: String,
    /// `https://makerworld.com/api/v1` (the download, shape A)
    web_api: String,
    /// `https://makerworld.com/en` (links to pages)
    site: String,
}

impl MakerWorld {
    pub fn new(web: WebClient) -> Self {
        Self {
            web,
            api: "https://api.bambulab.com/v1".into(),
            web_api: "https://makerworld.com/api/v1".into(),
            site: "https://makerworld.com/en".into(),
        }
    }

    /// Point both API bases at a fake server (tests).
    pub fn with_base(web: WebClient, base: &str) -> Self {
        Self {
            web,
            api: base.trim_end_matches('/').to_owned(),
            web_api: base.trim_end_matches('/').to_owned(),
            site: "https://makerworld.com/en".into(),
        }
    }

    fn url(&self, path: &str, params: &[(&str, String)]) -> Result<String, WebError> {
        let base = format!("{}/{path}", self.api);
        reqwest::Url::parse_with_params(&base, params)
            .map(|u| u.to_string())
            .map_err(|e| WebError::Invalid(format!("url: {e}")))
    }

    fn model_url(&self, id: &str, slug: Option<&str>) -> String {
        match slug.filter(|s| !s.is_empty()) {
            Some(s) => format!("{}/models/{id}-{s}", self.site),
            None => format!("{}/models/{id}", self.site),
        }
    }

    fn card(&self, d: &Value) -> Option<ModelCard> {
        let id = id_of(&d["id"])?;
        let c = &d["designCreator"];
        let handle = text(&c["handle"]);
        Some(ModelCard {
            site: Site::Makerworld,
            url: self.model_url(&id, d["slug"].as_str()),
            title: text(&d["title"]).unwrap_or_default(),
            cover: text(&d["cover"]).or_else(|| text(&d["coverUrl"])),
            designer: Designer {
                name: text(&c["name"]).unwrap_or_default(),
                id: id_of(&c["uid"]),
                url: handle.as_ref().map(|h| format!("{}/@{h}", self.site)),
                avatar: text(&c["avatar"]),
            },
            licence: text(&d["license"]),
            downloads: count(&d["downloadCount"]),
            likes: count(&d["likeCount"]),
            prints: count(&d["printCount"]),
            published_at: text(&d["createTime"]),
            nsfw: d["nsfw"].as_bool().unwrap_or(false),
            paid: d["isPointRedeemable"].as_bool().unwrap_or(false)
                || d["is_point_redeemable"].as_bool().unwrap_or(false),
            in_library: false,
            id,
        })
    }

    fn page(&self, v: &Value, offset: u64) -> Result<ModelPage, WebError> {
        let hits = v["hits"]
            .as_array()
            .ok_or_else(|| shape("search answer has no hits"))?;
        let items: Vec<ModelCard> = hits.iter().filter_map(|h| self.card(h)).collect();
        let total = count(&v["total"]);
        let next = offset + hits.len() as u64;
        let more = !hits.is_empty() && next < total.unwrap_or(0).min(SEARCH_END);
        Ok(ModelPage {
            items,
            next: more.then(|| next.to_string()),
            total,
        })
    }

    fn variant(&self, i: &Value, default_id: Option<&str>) -> Option<ProfileVariant> {
        let id = id_of(&i["id"])?;
        let info = &i["extention"]["modelInfo"];
        let fit = |c: &Value| {
            Some(PrinterFit {
                code: text(&c["devModelName"])?,
                name: text(&c["devProductName"]).unwrap_or_default(),
                nozzle: num(&c["nozzleDiameter"]),
            })
        };
        let filaments = |list: &Value| -> Vec<FilamentUse> {
            list.as_array()
                .map(|a| {
                    a.iter()
                        .map(|f| FilamentUse {
                            material: text(&f["type"]).unwrap_or_default(),
                            colour: text(&f["color"]),
                            grams: num(&f["usedG"]),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let plates = info["plates"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| PlateInfo {
                        index: count(&p["index"])
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0),
                        name: text(&p["name"]).unwrap_or_default(),
                        thumbnail: text(&p["thumbnail"]["url"]),
                        seconds: count(&p["prediction"]),
                        grams: num(&p["weight"]),
                        filaments: filaments(&p["filaments"]),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let rating_count = count(&i["ratingCount"]);
        let rating = match (num(&i["ratingScoreTotal"]), rating_count) {
            (Some(t), Some(n)) if n > 0 => Some(((t / n as f64) * 10.0).round() / 10.0),
            _ => None,
        };
        Some(ProfileVariant {
            profile_id: id_of(&i["profileId"]),
            title: text(&i["title"]).unwrap_or_default(),
            cover: text(&i["cover"]),
            is_default: i["isDefault"].as_bool().unwrap_or(false)
                || default_id == Some(id.as_str()),
            printer: fit(&info["compatibility"]),
            also_fits: info["otherCompatibility"]
                .as_array()
                .map(|a| a.iter().filter_map(fit).collect())
                .unwrap_or_default(),
            needs_ams: i["needAms"].as_bool().unwrap_or(false),
            seconds: count(&i["prediction"]),
            grams: num(&i["weight"]),
            filaments: filaments(&i["instanceFilaments"]),
            plates,
            rating,
            rating_count,
            downloads: count(&i["downloadCount"]),
            prints: count(&i["printCount"]),
            size_bytes: count(&info["f3mf"]["size"]).filter(|s| *s > 0),
            imported_at: None,
            id,
        })
    }

    fn parse_detail(&self, v: &Value) -> Result<ModelDetail, WebError> {
        let card = self
            .card(v)
            .ok_or_else(|| shape("model detail has no id"))?;
        let default_id = id_of(&v["defaultInstanceId"]);
        let mut profiles: Vec<ProfileVariant> = v["instances"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| self.variant(i, default_id.as_deref()))
                    .collect()
            })
            .unwrap_or_default();
        // Recommended first (the site's default), then the most downloaded.
        profiles.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then(b.downloads.unwrap_or(0).cmp(&a.downloads.unwrap_or(0)))
        });
        let ext = &v["designExtension"];
        let mut images: Vec<String> = Vec::new();
        for key in ["design_pictures", "real_pictures"] {
            if let Some(a) = ext[key].as_array() {
                images.extend(a.iter().filter_map(|p| text(&p["url"])));
            }
        }
        if images.is_empty() {
            images.extend(card.cover.clone());
        }
        let mut lic = card.licence.as_deref().and_then(licence::lookup);
        // MakerWorld sends the licence text; keep its first line as the summary source.
        if let (Some(l), Some(desc)) = (lic.as_mut(), v["licenseDescriptionInfo"].as_str()) {
            if l.commercial.is_none() {
                if let Ok(d) = serde_json::from_str::<Value>(desc) {
                    if let Some(t) = text(&d["title"]) {
                        l.summary = t;
                    }
                }
            }
        }
        Ok(ModelDetail {
            model_id: text(&v["modelId"]),
            description_html: text(&v["summary"]).unwrap_or_default(),
            images,
            tags: v["tags"]
                .as_array()
                .map(|a| a.iter().filter_map(text).collect())
                .unwrap_or_default(),
            categories: v["categories"]
                .as_array()
                .map(|a| a.iter().filter_map(|c| text(&c["name"])).collect())
                .unwrap_or_default(),
            licence: lic,
            updated_at: text(&v["updateTime"]),
            default_variant: profiles
                .first()
                .filter(|p| p.is_default)
                .map(|p| p.id.clone()),
            variants: profiles
                .into_iter()
                .map(|p| Variant::Profile(Box::new(p)))
                .collect(),
            review_count: None,
            card,
        })
    }
}

fn shape(detail: &str) -> WebError {
    WebError::Shape {
        site: "MakerWorld",
        detail: detail.into(),
    }
}

fn offset_of(cursor: Option<&str>) -> u64 {
    cursor.and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// What a download refusal means. `with_token`: a token was sent.
pub fn download_refusal(status: u16, body: &str, with_token: bool) -> WebError {
    let lower = body.to_ascii_lowercase();
    if super::http::is_challenge(body) {
        return WebError::Challenge(
            "MakerWorld answered with a browser check; open the model on MakerWorld instead".into(),
        );
    }
    // Forum reports: the daily limit shows as HTTP 418 or a captcha (doc 24 W12).
    if status == 418 || status == 429 || lower.contains("captcha") || lower.contains("limit") {
        return WebError::LimitReached(format!(
            "MakerWorld's daily download limit was reached (HTTP {status})"
        ));
    }
    let wants_login = status == 401 || lower.contains("log in") || lower.contains("login");
    match (wants_login, with_token) {
        (true, true) => WebError::TokenRejected(
            "MakerWorld refused the Bambu account's token; sign in again".into(),
        ),
        (true, false) => {
            WebError::NeedsSignIn("MakerWorld needs your Bambu account to download".into())
        }
        _ if status == 404 => {
            WebError::NotFound("this print profile is gone from MakerWorld".into())
        }
        _ => WebError::Unreachable(format!("MakerWorld refused the download (HTTP {status})")),
    }
}

#[async_trait]
impl ModelSource for MakerWorld {
    fn site(&self) -> Site {
        Site::Makerworld
    }

    fn info(&self) -> SiteInfo {
        SiteInfo {
            site: Site::Makerworld,
            label: "MakerWorld".into(),
            home_url: self.site.clone(),
            search_sorts: SORTS
                .iter()
                .map(|(k, l)| SortOption {
                    key: (*k).into(),
                    label: (*l).into(),
                })
                .collect(),
            licences: LICENCES.iter().map(|s| (*s).into()).collect(),
            download_needs_account: true,
        }
    }

    async fn home(&self) -> Result<Vec<FeedRow>, WebError> {
        let url = format!("{}/search-service/homepage/nav", self.api);
        let rows = match self.web.get_json(&url, Some(ttl::CATEGORIES)).await {
            Ok(v) => v["navs"]
                .as_array()
                .map(|a| {
                    a.iter()
                        // type 3 = Following (needs a login); "For You" is per user.
                        .filter(|n| {
                            n["type"].as_i64() != Some(3) && n["key"].as_str() != Some("Foryou")
                        })
                        .filter_map(|n| {
                            Some(FeedRow {
                                key: text(&n["key"])?,
                                title: text(&n["name"])?,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            Err(e) => {
                tracing::warn!("makerworld: home nav failed, using the snapshot: {e}");
                Vec::new()
            }
        };
        if rows.is_empty() {
            return Ok(NAV_SNAPSHOT
                .iter()
                .map(|(k, t)| FeedRow {
                    key: (*k).into(),
                    title: (*t).into(),
                })
                .collect());
        }
        Ok(rows)
    }

    async fn feed(&self, key: &str, cursor: Option<&str>) -> Result<ModelPage, WebError> {
        let seed = offset_of(cursor);
        let url = self.url(
            "search-service/select/design/nav2",
            &[
                ("navKey", key.to_owned()),
                ("limit", PAGE.to_string()),
                ("seed", seed.to_string()),
            ],
        )?;
        let v = self.web.get_json(&url, Some(ttl::FEED)).await?;
        let hits = v["hits"]
            .as_array()
            .ok_or_else(|| shape("feed answer has no hits"))?;
        let items: Vec<ModelCard> = hits
            .iter()
            .filter(|h| h["type"].as_i64() == Some(0))
            .filter_map(|h| self.card(&h["design"]))
            .collect();
        let next = count(&v["seed"]).unwrap_or(seed + hits.len() as u64);
        let more = v["hasMore"].as_bool().unwrap_or(false) && !hits.is_empty();
        Ok(ModelPage {
            items,
            next: more.then(|| next.to_string()),
            total: None,
        })
    }

    async fn categories(&self) -> Result<Vec<Category>, WebError> {
        Ok(CATEGORY_SNAPSHOT
            .iter()
            .map(|(id, name, kids)| Category {
                id: id.to_string(),
                name: (*name).into(),
                children: kids
                    .iter()
                    .map(|(id, name)| Category {
                        id: id.to_string(),
                        name: (*name).into(),
                        children: Vec::new(),
                    })
                    .collect(),
            })
            .collect())
    }

    async fn search(&self, q: &SearchQuery) -> Result<ModelPage, WebError> {
        let offset = offset_of(q.cursor.as_deref());
        let query = q.query.trim();
        let default_sort = if query.is_empty() {
            "hotScore"
        } else {
            "score"
        };
        let sort = q
            .sort
            .as_deref()
            .filter(|s| SORTS.iter().any(|(k, _)| k == s))
            .unwrap_or(default_sort);
        let mut params = vec![
            ("keyword", query.to_owned()),
            ("limit", PAGE.to_string()),
            ("offset", offset.to_string()),
            ("orderBy", sort.to_owned()),
        ];
        if let Some(c) = q
            .category
            .as_deref()
            .filter(|c| c.chars().all(|ch| ch.is_ascii_digit()) && !c.is_empty())
        {
            params.push(("categories", c.to_owned()));
        }
        // Several licences go comma-separated (probe: `licenses=CC0,BY` returned only those).
        let lic: Vec<&str> = q
            .licences
            .iter()
            .map(String::as_str)
            .filter(|l| LICENCES.contains(l))
            .collect();
        if !lic.is_empty() {
            params.push(("licenses", lic.join(",")));
        }
        let url = self.url("search-service/select/design2", &params)?;
        let v = self.web.get_json(&url, Some(ttl::FEED)).await?;
        self.page(&v, offset)
    }

    async fn detail(&self, id: &str) -> Result<ModelDetail, WebError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(WebError::Invalid(format!(
                "not a MakerWorld model id: {id}"
            )));
        }
        let url = format!("{}/design-service/design/{id}", self.api);
        let v = self.web.get_json(&url, Some(ttl::DETAIL)).await?;
        self.parse_detail(&v)
    }

    async fn reviews(&self, id: &str, cursor: Option<&str>) -> Result<ReviewPage, WebError> {
        let offset = offset_of(cursor);
        let url = self.url(
            "comment-service/commentandrating",
            &[
                ("designId", id.to_owned()),
                ("type", "2".into()),
                ("offset", offset.to_string()),
                ("limit", PAGE.to_string()),
            ],
        )?;
        let v = self.web.get_json(&url, Some(ttl::FEED)).await?;
        let hits = v["hits"]
            .as_array()
            .ok_or_else(|| shape("reviews answer has no hits"))?;
        let items = hits
            .iter()
            .filter_map(|h| {
                let r = if h["ratingItem"].is_object() {
                    &h["ratingItem"]
                } else {
                    &h["comment"]
                };
                Some(Review {
                    id: id_of(&r["id"])?,
                    author: Designer {
                        name: text(&r["creator"]["name"]).unwrap_or_default(),
                        id: id_of(&r["creator"]["uid"]),
                        url: text(&r["creator"]["handle"]).map(|h| format!("{}/@{h}", self.site)),
                        avatar: text(&r["creator"]["avatar"]),
                    },
                    stars: num(&r["score"]).filter(|s| *s > 0.0),
                    text: text(&r["content"]).unwrap_or_default(),
                    images: r["images"]
                        .as_array()
                        .map(|a| a.iter().filter_map(text).collect())
                        .unwrap_or_default(),
                    variant_id: id_of(&r["instanceId"]).filter(|i| i != "0"),
                    variant_title: text(&r["instInfo"]["title"]),
                    printed_ok: r["successPrinted"].as_bool(),
                    created_at: text(&r["createTime"]),
                })
            })
            .collect();
        let total = count(&v["total"]);
        let next = offset + hits.len() as u64;
        Ok(ReviewPage {
            items,
            next: (!hits.is_empty() && next < total.unwrap_or(0)).then(|| next.to_string()),
            total,
        })
    }

    async fn resolve_download(
        &self,
        _id: &str,
        variant_ids: &[String],
        auth: Auth<'_>,
    ) -> Result<Vec<RemoteFile>, WebError> {
        let mut out = Vec::new();
        for vid in variant_ids {
            if vid.is_empty() || !vid.chars().all(|c| c.is_ascii_digit()) {
                return Err(WebError::Invalid(format!(
                    "not a MakerWorld profile id: {vid}"
                )));
            }
            let url = format!(
                "{}/design-service/instance/{vid}/f3mf?type=download",
                self.web_api
            );
            let a = self
                .web
                .send(reqwest::Method::GET, &url, None, auth.map(|t| t.expose()))
                .await?;
            let v: Option<Value> = serde_json::from_str(&a.text).ok();
            let link = v.as_ref().and_then(|v| text(&v["url"]));
            match (a.status, link) {
                (200..=299, Some(link)) => {
                    let name = v
                        .as_ref()
                        .and_then(|v| text(&v["name"]))
                        .unwrap_or_else(|| format!("{vid}.3mf"));
                    out.push(RemoteFile {
                        variant_id: vid.clone(),
                        url: link,
                        file_name: name,
                        size: None,
                    });
                }
                (s, _) => return Err(download_refusal(s, &a.text, auth.is_some())),
            }
        }
        Ok(out)
    }

    fn parse_url(&self, url: &str) -> Option<ParsedModelUrl> {
        let u = url::Url::parse(url.trim()).ok()?;
        if Site::of_url(url)? != Site::Makerworld {
            return None;
        }
        let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
        let at = segs.iter().position(|s| *s == "models")?;
        let id: String = segs
            .get(at + 1)?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if id.is_empty() {
            return None;
        }
        let profile_id = u
            .fragment()
            .and_then(|f| f.strip_prefix("profileId-"))
            .map(|p| {
                p.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
            })
            .filter(|p| !p.is_empty());
        Some(ParsedModelUrl {
            site: Site::Makerworld,
            model_id: id,
            profile_id,
        })
    }
}

/// A signed-in person's own MakerWorld list (probe 2026-12-17: all need the token).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, rename = "MakerworldList")]
pub enum MyList {
    /// Models the account liked (`design-service/my/design/like`).
    Liked,
    /// The account's MakerWorld download history (`my/favorites/download/designs`).
    Downloaded,
}

/// One of the account's MakerWorld collections ("Saved").
#[derive(Debug, Clone, PartialEq, serde::Serialize, ts_rs::TS)]
#[ts(export, rename = "MakerworldCollection")]
pub struct MyCollection {
    pub id: String,
    pub title: String,
    /// Shown on the person's public profile (MakerWorld status 2).
    pub public: bool,
    /// MakerWorld's default collection (where "Save" goes).
    pub is_default: bool,
    #[ts(type = "number")]
    pub count: u64,
    /// Up to four model images.
    pub covers: Vec<String>,
}

impl MakerWorld {
    /// GET with the account's token, never cached (answers are per account).
    async fn get_mine(&self, url: &str, token: &Token) -> Result<Value, WebError> {
        let a = self
            .web
            .send(reqwest::Method::GET, url, None, Some(token.expose()))
            .await?;
        if a.status == 401 || a.status == 403 {
            return Err(WebError::TokenRejected(
                "MakerWorld refused the Bambu account's token; sign in again".into(),
            ));
        }
        super::http::json_or_error(&super::http::host_of(url)?, &a)
    }

    /// The account's liked models or download history.
    pub async fn my_list(
        &self,
        list: MyList,
        cursor: Option<&str>,
        token: &Token,
    ) -> Result<ModelPage, WebError> {
        let offset = offset_of(cursor);
        let path = match list {
            MyList::Liked => "design-service/my/design/like",
            MyList::Downloaded => "design-service/my/favorites/download/designs",
        };
        let url = self.url(
            path,
            &[("limit", PAGE.to_string()), ("offset", offset.to_string())],
        )?;
        let v = self.get_mine(&url, token).await?;
        self.page(&v, offset)
    }

    /// The account's collections, default first.
    pub async fn my_collections(&self, token: &Token) -> Result<Vec<MyCollection>, WebError> {
        let url = self.url(
            "design-service/my/favorites/listlite",
            &[("limit", "100".into()), ("offset", "0".into())],
        )?;
        let v = self.get_mine(&url, token).await?;
        let hits = v["hits"]
            .as_array()
            .ok_or_else(|| shape("collections answer has no hits"))?;
        let mut raw: Vec<&Value> = hits.iter().collect();
        if let Some(d) = v.get("default").filter(|d| d.is_object()) {
            if !raw.iter().any(|h| h["id"] == d["id"]) {
                raw.insert(0, d);
            }
        }
        let mut out: Vec<MyCollection> = raw
            .into_iter()
            .filter_map(|c| {
                Some(MyCollection {
                    id: id_of(&c["id"])?,
                    title: text(&c["title"]).unwrap_or_default(),
                    public: c["status"].as_i64() == Some(2),
                    is_default: c["isDefault"].as_bool().unwrap_or(false),
                    count: count(&c["designCnt"]).unwrap_or(0),
                    covers: c["designCover"]
                        .as_array()
                        .map(|a| a.iter().filter_map(text).take(4).collect())
                        .unwrap_or_default(),
                })
            })
            .collect();
        out.sort_by_key(|c| !c.is_default);
        Ok(out)
    }

    /// The models in one of the account's collections.
    pub async fn collection(
        &self,
        id: &str,
        cursor: Option<&str>,
        token: &Token,
    ) -> Result<ModelPage, WebError> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(WebError::Invalid(format!("not a collection id: {id}")));
        }
        let offset = offset_of(cursor);
        let url = self.url(
            &format!("design-service/favorites/{id}/designs"),
            &[("limit", PAGE.to_string()), ("offset", offset.to_string())],
        )?;
        let v = self.get_mine(&url, token).await?;
        self.page(&v, offset)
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

    fn mw() -> MakerWorld {
        MakerWorld::new(WebClient::new().expect("client"))
    }

    #[test]
    fn search_hits_become_cards() {
        let page = mw().page(&fixture("mw_search.json"), 0).expect("page");
        assert_eq!(page.items.len(), 2);
        let c = &page.items[0];
        assert_eq!(c.id, "438261");
        assert_eq!(c.title, "Cable clips (A1, A1 mini without AMS)");
        assert_eq!(c.licence.as_deref(), Some("Standard Digital File License"));
        assert_eq!(c.designer.name, "Michal");
        assert!(c
            .url
            .starts_with("https://makerworld.com/en/models/438261-cable-clips"));
        assert!(c.downloads.unwrap_or(0) > 1000);
        assert_eq!(page.next.as_deref(), Some("2"));
        assert_eq!(page.total, Some(3291));
    }

    #[test]
    fn detail_has_profiles_default_first() {
        let d = mw()
            .parse_detail(&fixture("mw_detail.json"))
            .expect("detail");
        assert_eq!(d.model_id.as_deref(), Some("US5ed3a82d150149"));
        assert_eq!(d.licence.as_ref().map(|l| l.code.as_str()), Some("SDFL"));
        assert_eq!(d.default_variant.as_deref(), Some("343656"));
        assert!(!d.images.is_empty());
        let Some(Variant::Profile(p)) = d.variants.first() else {
            panic!("no profile");
        };
        assert_eq!(p.id, "343656");
        assert_eq!(p.profile_id.as_deref(), Some("70192642"));
        assert!(p.is_default);
        assert_eq!(p.printer.as_ref().map(|f| f.code.as_str()), Some("N1"));
        assert!(p
            .also_fits
            .iter()
            .any(|f| f.code == "N2S" && f.name == "A1"));
        assert_eq!(p.size_bytes, Some(815_445));
        assert_eq!(p.plates.len(), 1);
        assert_eq!(p.plates[0].filaments[0].material, "PLA");
        assert_eq!(p.filaments[0].colour.as_deref(), Some("#00AE42"));
        assert!(p.rating.is_some_and(|r| (0.0..=5.0).contains(&r)));
    }

    #[test]
    fn urls_parse() {
        let m = mw();
        let p = m
            .parse_url("https://makerworld.com/en/models/438261-cable-clips-a1#profileId-70192642")
            .expect("parsed");
        assert_eq!(
            (p.model_id.as_str(), p.profile_id.as_deref()),
            ("438261", Some("70192642"))
        );
        assert_eq!(
            m.parse_url("https://makerworld.com/models/12")
                .map(|p| p.model_id),
            Some("12".into())
        );
        assert!(m.parse_url("https://makerworld.com/en/contests").is_none());
        assert!(m
            .parse_url("https://www.printables.com/model/1-x")
            .is_none());
    }

    #[test]
    fn refusals_are_worded() {
        assert!(matches!(
            download_refusal(
                403,
                r#"{"code":1,"error":"Please log in to download models."}"#,
                false
            ),
            WebError::NeedsSignIn(_)
        ));
        assert!(matches!(
            download_refusal(
                403,
                r#"{"code":1,"error":"Please log in to download models."}"#,
                true
            ),
            WebError::TokenRejected(_)
        ));
        assert!(matches!(
            download_refusal(418, "", true),
            WebError::LimitReached(_)
        ));
        assert!(matches!(
            download_refusal(200, "<html>captcha</html>", true),
            WebError::LimitReached(_)
        ));
        assert!(matches!(
            download_refusal(403, "<title>Just a moment...</title>", true),
            WebError::Challenge(_)
        ));
    }

    #[tokio::test]
    async fn adapter_against_a_fake_site() {
        let site = FakeSite::start(&[
            ("/search-service/homepage/nav", fixture("mw_nav.json")),
            (
                "/search-service/select/design/nav2",
                fixture("mw_feed.json"),
            ),
            ("/search-service/select/design2", fixture("mw_search.json")),
            ("/design-service/design/438261", fixture("mw_detail.json")),
            (
                "/comment-service/commentandrating",
                fixture("mw_comments.json"),
            ),
            (
                "/design-service/instance/343656/f3mf",
                fixture("mw_download_a.json"),
            ),
        ])
        .await;
        let m = MakerWorld::with_base(WebClient::new().expect("client").without_gap(), &site.base);

        let home = m.home().await.expect("home");
        assert_eq!(home[0].key, "Trending");
        assert!(home
            .iter()
            .all(|r| r.key != "Following" && r.key != "Foryou"));

        let feed = m.feed("Trending", None).await.expect("feed");
        assert_eq!(feed.items.len(), 3);
        assert!(feed.next.is_some());

        let q = SearchQuery {
            query: "cable clip".into(),
            licences: vec!["BY".into(), "CC0".into(), "bogus".into()],
            category: Some("700".into()),
            ..Default::default()
        };
        m.search(&q).await.expect("search");
        let asked = site.last_query("/search-service/select/design2");
        assert!(asked.contains("keyword=cable+clip"), "{asked}");
        assert!(asked.contains("orderBy=score"), "{asked}");
        assert!(asked.contains("licenses=BY%2CCC0"), "{asked}");
        assert!(asked.contains("categories=700"), "{asked}");

        let d = m.detail("438261").await.expect("detail");
        assert_eq!(d.card.id, "438261");
        assert!(m.detail("../x").await.is_err());

        let r = m.reviews("438261", None).await.expect("reviews");
        assert_eq!(r.items.len(), 2);
        assert_eq!(r.items[0].stars, Some(5.0));
        assert_eq!(r.items[0].variant_id.as_deref(), Some("343656"));

        let token = crate::bambu_cloud::Token::new("test-token".into());
        let files = m
            .resolve_download("438261", &["343656".into()], Some(&token))
            .await
            .expect("download link");
        assert_eq!(files[0].file_name, "Cable clips (A1 mini without AMS).3mf");
        assert_eq!(
            site.last_auth("/design-service/instance/343656/f3mf")
                .as_deref(),
            Some("Bearer test-token")
        );

        // The cache answers a repeated detail without a second request.
        let before = site.hits("/design-service/design/438261");
        m.detail("438261").await.expect("cached");
        assert_eq!(site.hits("/design-service/design/438261"), before);
    }

    #[tokio::test]
    async fn signed_out_download_asks_for_an_account() {
        let site = FakeSite::start_with_status(&[(
            "/design-service/instance/1/f3mf",
            403,
            fixture("mw_download_a_signed_out.json"),
        )])
        .await;
        let m = MakerWorld::with_base(WebClient::new().expect("client").without_gap(), &site.base);
        let e = m
            .resolve_download("9", &["1".into()], None)
            .await
            .expect_err("refused");
        assert!(matches!(e, WebError::NeedsSignIn(_)), "{e:?}");
    }

    #[tokio::test]
    async fn my_lists_send_the_token_and_are_not_cached() {
        let site = FakeSite::start(&[
            (
                "/design-service/my/favorites/listlite",
                fixture("mw_my_collections.json"),
            ),
            (
                "/design-service/favorites/1001/designs",
                fixture("mw_my_collection_designs.json"),
            ),
            (
                "/design-service/my/design/like",
                fixture("mw_my_liked.json"),
            ),
            (
                "/design-service/my/favorites/download/designs",
                fixture("mw_my_downloaded.json"),
            ),
        ])
        .await;
        let m = MakerWorld::with_base(WebClient::new().expect("client").without_gap(), &site.base);
        let token = Token::new("mine".into());

        let cols = m.my_collections(&token).await.expect("collections");
        assert_eq!(cols.len(), 2);
        assert!(cols[0].is_default && !cols[0].public);
        assert_eq!(cols[0].count, 3);
        assert!(cols[1].public);
        assert_eq!(
            site.last_auth("/design-service/my/favorites/listlite")
                .as_deref(),
            Some("Bearer mine")
        );

        let page = m.collection("1001", None, &token).await.expect("designs");
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.next.as_deref(), Some("2"));
        assert!(m.collection("../1", None, &token).await.is_err());

        let liked = m.my_list(MyList::Liked, None, &token).await.expect("liked");
        assert_eq!(liked.items.len(), 2);
        m.my_list(MyList::Liked, None, &token).await.expect("again");
        assert_eq!(
            site.hits("/design-service/my/design/like"),
            2,
            "never cached"
        );
        let dl = m
            .my_list(MyList::Downloaded, Some("20"), &token)
            .await
            .expect("downloaded");
        assert_eq!(dl.items.len(), 2);
        assert!(site
            .last_query("/design-service/my/favorites/download/designs")
            .contains("offset=20"));
    }

    #[tokio::test]
    async fn a_refused_token_on_my_lists_says_sign_in_again() {
        let site = FakeSite::start_with_status(&[(
            "/design-service/my/design/like",
            401,
            serde_json::json!({"code": 1, "error": "unauthorized"}),
        )])
        .await;
        let m = MakerWorld::with_base(WebClient::new().expect("client").without_gap(), &site.base);
        let e = m
            .my_list(MyList::Liked, None, &Token::new("old".into()))
            .await
            .expect_err("refused");
        assert!(matches!(e, WebError::TokenRejected(_)), "{e:?}");
    }
}
