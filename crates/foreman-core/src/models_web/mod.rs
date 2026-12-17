//! Models tab backend (doc 24): browse MakerWorld and Printables, then import a model
//! into the Library.
//!
//! Every request to the sites is made here (desktop and server alike), so no token and
//! no third-party script ever reaches the webview. One [`ModelSource`] trait, one adapter
//! per site, common card/detail types so the UI has one renderer.
//!
//! - [`http`]: the shared client: per-host limiter (2 req/s, 4 in flight, back-off on
//!   429/5xx) and a response cache (feeds 10 min, detail 1 h, categories 7 days).
//! - [`makerworld`], [`printables`]: the adapters. Shapes are in `docs/models-web-probe.md`.
//! - [`licence`]: licence codes → name, plain-English summary, what they allow.
//! - [`images`]: the image proxy (site CDNs only) with a disk LRU cache.
//! - [`import`]: Library provenance (`library_source`) and the MakerWorld daily
//!   download count (`makerworld_download`).

pub mod http;
pub mod images;
pub mod import;
pub mod licence;
pub mod makerworld;
pub mod printables;
#[cfg(test)]
pub(crate) mod test_server;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{bambu_cloud::Token, error::AppError};

pub use licence::Licence;

/// A model site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Site {
    Makerworld,
    Printables,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::Makerworld, Site::Printables];

    pub fn parse(s: &str) -> Result<Self, AppError> {
        match s.to_ascii_lowercase().as_str() {
            "makerworld" => Ok(Self::Makerworld),
            "printables" => Ok(Self::Printables),
            other => Err(AppError::InvalidInput(format!(
                "unknown model site '{other}'"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Makerworld => "makerworld",
            Self::Printables => "printables",
        }
    }

    /// Display name, also the Library folder (`Models/<label>/…`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Makerworld => "MakerWorld",
            Self::Printables => "Printables",
        }
    }

    /// Which site a pasted URL belongs to (host only; the adapter parses the rest).
    pub fn of_url(url: &str) -> Option<Self> {
        let host = url::Url::parse(url.trim())
            .ok()?
            .host_str()?
            .to_ascii_lowercase();
        let host = host.trim_start_matches("www.");
        match host {
            "makerworld.com" | "makerworld.com.cn" => Some(Self::Makerworld),
            "printables.com" => Some(Self::Printables),
            _ => None,
        }
    }
}

/// Why a site call failed. The UI words each one (W10: "Not reachable — open the site").
#[derive(Debug, Clone, thiserror::Error)]
pub enum WebError {
    /// Network error, timeout, 5xx.
    #[error("{0}")]
    Unreachable(String),
    /// The site answered with a shape the parser does not know (API changed).
    #[error("unexpected answer from {site}: {detail}")]
    Shape { site: &'static str, detail: String },
    /// A Cloudflare/Turnstile challenge: only a browser gets past it. Never worked around.
    #[error("{0}")]
    Challenge(String),
    /// The download needs an account and none was given.
    #[error("{0}")]
    NeedsSignIn(String),
    /// The account's token was refused (HTTP 401 or "please log in" with a token).
    #[error("{0}")]
    TokenRejected(String),
    /// MakerWorld's daily download limit (HTTP 418/429 or a captcha). Never worked around.
    #[error("{0}")]
    LimitReached(String),
    /// Too many requests (429) outside a download: wait and try again.
    #[error("{0}")]
    RateLimited(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
}

impl From<WebError> for AppError {
    fn from(e: WebError) -> Self {
        match e {
            WebError::NotFound(m) => AppError::NotFound(m),
            WebError::Invalid(m) => AppError::InvalidInput(m),
            other => AppError::Driver(other.to_string()),
        }
    }
}

/// The person who uploaded a model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelDesigner")]
pub struct Designer {
    pub name: String,
    /// Site id or handle (for "more by this designer").
    pub id: Option<String>,
    pub url: Option<String>,
    pub avatar: Option<String>,
}

/// One model in a grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelCard {
    pub site: Site,
    /// The site's model id (MakerWorld design id, Printables print id).
    pub id: String,
    pub title: String,
    /// The model page on the site.
    pub url: String,
    /// Cover image (a site CDN URL; the server rewrites it to its image proxy).
    pub cover: Option<String>,
    pub designer: Designer,
    /// Licence code as the site gives it (`BY-NC-SA`, `CC-BY-SA`, …), see [`Licence`].
    pub licence: Option<String>,
    #[ts(type = "number | null")]
    pub downloads: Option<u64>,
    #[ts(type = "number | null")]
    pub likes: Option<u64>,
    #[ts(type = "number | null")]
    pub prints: Option<u64>,
    /// RFC 3339.
    pub published_at: Option<String>,
    pub nsfw: bool,
    /// Paid / members-only (Printables Club, MakerWorld exclusive): not importable for free.
    pub paid: bool,
    /// Already in the Library (filled by the server from `library_source`).
    pub in_library: bool,
}

/// A page of cards. `next` is an opaque cursor for the following page.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelPage {
    pub items: Vec<ModelCard>,
    pub next: Option<String>,
    #[ts(type = "number | null")]
    pub total: Option<u64>,
}

/// A row on a site's home: a feed with a key for [`ModelSource::feed`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FeedRow {
    pub key: String,
    pub title: String,
}

/// A sort option for search or feeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SortOption {
    pub key: String,
    pub label: String,
}

/// A category; `children` one level deep (both sites have two levels).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelCategory")]
pub struct Category {
    pub id: String,
    pub name: String,
    pub children: Vec<Category>,
}

/// What a site can do, for the filter bar.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SiteInfo {
    pub site: Site,
    pub label: String,
    pub home_url: String,
    pub search_sorts: Vec<SortOption>,
    /// Licence filter values (site codes).
    pub licences: Vec<String>,
    /// Import works without an account.
    pub download_needs_account: bool,
}

/// Search with filters. Empty `query` = browse with the filters only.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelSearch")]
pub struct SearchQuery {
    #[serde(default)]
    pub query: String,
    pub sort: Option<String>,
    pub category: Option<String>,
    /// Site licence codes; any of them matches.
    #[serde(default)]
    pub licences: Vec<String>,
    /// Only models published in the last N days.
    pub days: Option<u32>,
    pub cursor: Option<String>,
}

/// A printer a MakerWorld profile was made for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrinterFit {
    /// Bambu model code (`N2S` = A1), matches `file_meta.printer_model_id`.
    pub code: String,
    /// Human name (`A1`).
    pub name: String,
    pub nozzle: Option<f64>,
}

/// One filament of a profile or plate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelFilamentUse")]
pub struct FilamentUse {
    /// PLA, PETG, …
    pub material: String,
    /// `#RRGGBB` as the site gives it.
    pub colour: Option<String>,
    pub grams: Option<f64>,
}

/// One plate of a MakerWorld profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlateInfo {
    pub index: u32,
    pub name: String,
    pub thumbnail: Option<String>,
    #[ts(type = "number | null")]
    pub seconds: Option<u64>,
    pub grams: Option<f64>,
    pub filaments: Vec<FilamentUse>,
}

/// A MakerWorld print profile or a Printables file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export, rename = "ModelVariant")]
pub enum Variant {
    /// MakerWorld print profile ("instance"): a project 3MF.
    Profile(Box<ProfileVariant>),
    /// A Printables file.
    File(FileVariant),
}

impl Variant {
    pub fn id(&self) -> &str {
        match self {
            Self::Profile(p) => &p.id,
            Self::File(f) => &f.id,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Profile(p) => &p.title,
            Self::File(f) => &f.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProfileVariant {
    /// Instance id (the download goes by this).
    pub id: String,
    /// `profileId` (MakerWorld links carry `#profileId-<n>`).
    pub profile_id: Option<String>,
    pub title: String,
    pub cover: Option<String>,
    pub is_default: bool,
    /// The printer it was sliced for, then the other printers the site lists as fitting.
    pub printer: Option<PrinterFit>,
    pub also_fits: Vec<PrinterFit>,
    pub needs_ams: bool,
    #[ts(type = "number | null")]
    pub seconds: Option<u64>,
    pub grams: Option<f64>,
    pub filaments: Vec<FilamentUse>,
    pub plates: Vec<PlateInfo>,
    /// 0–5 stars.
    pub rating: Option<f64>,
    #[ts(type = "number | null")]
    pub rating_count: Option<u64>,
    #[ts(type = "number | null")]
    pub downloads: Option<u64>,
    #[ts(type = "number | null")]
    pub prints: Option<u64>,
    #[ts(type = "number | null")]
    pub size_bytes: Option<u64>,
    /// Imported already (filled by the server): RFC 3339 of the import.
    pub imported_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileVariant {
    /// `<type>:<file id>` (Printables ids are per type).
    pub id: String,
    pub name: String,
    /// `stl` (also 3MF/STEP model files), `gcode`, `sla`, `other`.
    pub file_type: String,
    pub folder: Option<String>,
    #[ts(type = "number | null")]
    pub size_bytes: Option<u64>,
    pub imported_at: Option<String>,
}

/// A model page.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ModelDetail {
    pub card: ModelCard,
    /// The site's internal model id where it differs from `card.id` (MakerWorld `US…`).
    pub model_id: Option<String>,
    /// HTML as the site gives it (the UI renders it sanitised).
    pub description_html: String,
    pub images: Vec<String>,
    pub tags: Vec<String>,
    pub categories: Vec<String>,
    pub licence: Option<Licence>,
    /// RFC 3339; "Check for update" compares it.
    pub updated_at: Option<String>,
    pub variants: Vec<Variant>,
    /// Id of the variant the site recommends.
    pub default_variant: Option<String>,
    #[ts(type = "number | null")]
    pub review_count: Option<u64>,
}

/// A print review (MakerWorld ratings).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, rename = "ModelReview")]
pub struct Review {
    pub id: String,
    pub author: Designer,
    /// 1–5.
    pub stars: Option<f64>,
    pub text: String,
    pub images: Vec<String>,
    /// Which profile it was printed with.
    pub variant_id: Option<String>,
    pub variant_title: Option<String>,
    pub printed_ok: Option<bool>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewPage {
    pub items: Vec<Review>,
    pub next: Option<String>,
    #[ts(type = "number | null")]
    pub total: Option<u64>,
}

/// A file to fetch for an import: a signed, short-lived link. Never sent to the UI.
#[derive(Debug, Clone)]
pub struct RemoteFile {
    /// The variant this file is (its `library_source.remote_variant_id`).
    pub variant_id: String,
    pub url: String,
    pub file_name: String,
    pub size: Option<u64>,
}

/// A model link pasted or dropped into Foreman (W7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ParsedModelUrl {
    pub site: Site,
    pub model_id: String,
    /// A profile named in the link (MakerWorld `#profileId-<n>`), to preselect.
    pub profile_id: Option<String>,
}

/// Credentials for a download. MakerWorld: the Bambu Cloud token. Printables: a
/// Printables token if the owner gives one (signed out, its downloads need a browser).
pub type Auth<'a> = Option<&'a Token>;

/// One model site.
#[async_trait]
pub trait ModelSource: Send + Sync {
    fn site(&self) -> Site;
    fn info(&self) -> SiteInfo;
    /// Home rows (no items: the UI loads a row with [`feed`](Self::feed) when it shows).
    async fn home(&self) -> Result<Vec<FeedRow>, WebError>;
    async fn feed(&self, key: &str, cursor: Option<&str>) -> Result<ModelPage, WebError>;
    async fn categories(&self) -> Result<Vec<Category>, WebError>;
    async fn search(&self, q: &SearchQuery) -> Result<ModelPage, WebError>;
    async fn detail(&self, id: &str) -> Result<ModelDetail, WebError>;
    async fn variants(&self, id: &str) -> Result<Vec<Variant>, WebError> {
        Ok(self.detail(id).await?.variants)
    }
    async fn reviews(&self, id: &str, cursor: Option<&str>) -> Result<ReviewPage, WebError>;
    /// Mint download links for `variant_ids` of model `id`. Only called when the user
    /// presses Import (MakerWorld links live about five minutes).
    async fn resolve_download(
        &self,
        id: &str,
        variant_ids: &[String],
        auth: Auth<'_>,
    ) -> Result<Vec<RemoteFile>, WebError>;
    fn parse_url(&self, url: &str) -> Option<ParsedModelUrl>;
}

/// Read a JSON number that may come as a number or a numeric string.
pub(crate) fn num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| {
        v.as_str()
            .and_then(|s| s.trim().trim_end_matches('%').parse().ok())
    })
}

pub(crate) fn count(v: &serde_json::Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().and_then(|i| u64::try_from(i).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A non-empty string field.
pub(crate) fn text(v: &serde_json::Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// An id that may be a number or a string.
pub(crate) fn id_of(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_of_url() {
        assert_eq!(
            Site::of_url("https://makerworld.com/en/models/438261-cable-clips#profileId-70192642"),
            Some(Site::Makerworld)
        );
        assert_eq!(
            Site::of_url("https://www.printables.com/model/359285-klamma"),
            Some(Site::Printables)
        );
        assert_eq!(Site::of_url("https://thingiverse.com/thing:1"), None);
        assert_eq!(Site::of_url("not a url"), None);
    }

    #[test]
    fn loose_numbers() {
        use serde_json::json;
        assert_eq!(num(&json!("20%")), Some(20.0));
        assert_eq!(num(&json!(1.5)), Some(1.5));
        assert_eq!(count(&json!("17")), Some(17));
        assert_eq!(count(&json!(-1)), None);
        assert_eq!(id_of(&json!(343656)), Some("343656".into()));
        assert_eq!(id_of(&json!("")), None);
    }
}
