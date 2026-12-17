//! Models tab API (doc 24 §4). Every site request goes through the server; images too.
//!
//! - `GET  /api/models-web/sites` — what each site offers (sorts, licences, account needs)
//! - `GET  /api/models-web/health` — last success / failure per site host (W10)
//! - `GET  /api/models-web/home/{site}` — home rows (keys for `feed`)
//! - `GET  /api/models-web/feed/{site}/{key}?cursor=` — one row's cards
//! - `GET  /api/models-web/categories/{site}`
//! - `GET  /api/models-web/search/{site}?query=&sort=&category=&licences=a,b&days=&cursor=`
//! - `GET  /api/models-web/model/{site}/{id}` — detail with variants, licence, "In Library"
//! - `GET  /api/models-web/reviews/{site}/{id}?cursor=`
//! - `POST /api/models-web/resolve-url` — `{url}` → site + model id (W7)
//! - `GET  /api/models-web/img?u=&w=` — image proxy, site CDNs only, disk cache
//! - `POST /api/models-web/import` — `{site, model_id, variant_ids, account_id?, again?}`
//!   → a transfer (progress over `/ws/events` transfer events) or "already in the Library"
//! - `GET  /api/models-web/makerworld/usage` — per account `{today, limit, blocked_until}`
//! - `GET  /api/library/files/{id}/source` — where an imported file came from (W8)
//!
//! Image URLs in answers are rewritten to the proxy; the MakerWorld token never leaves
//! the server.

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use foreman_core::{
    events::TransferInfo,
    models_web::{
        http::HostHealth,
        import::{self, LibrarySource, MakerworldUsage},
        Category, FeedRow, ModelCard, ModelDetail, ModelPage, ParsedModelUrl, ReviewPage,
        SearchQuery, Site, SiteInfo, Variant, WebError,
    },
    repo::bambu_account,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ssh::{ApiError, ApiResult};
use crate::{models_web::ImportPlan, state::AppState};

fn web_err(e: WebError) -> ApiError {
    let (status, code) = match &e {
        WebError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        WebError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
        WebError::NeedsSignIn(_) => (StatusCode::CONFLICT, "needs_sign_in"),
        WebError::TokenRejected(_) => (StatusCode::CONFLICT, "token_rejected"),
        WebError::LimitReached(_) => (StatusCode::TOO_MANY_REQUESTS, "limit_reached"),
        WebError::RateLimited(_) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        WebError::Challenge(_) => (StatusCode::BAD_GATEWAY, "site_challenge"),
        WebError::Shape { .. } => (StatusCode::BAD_GATEWAY, "site_changed"),
        WebError::Unreachable(_) => (StatusCode::BAD_GATEWAY, "site_unreachable"),
    };
    ApiError {
        status,
        message: e.to_string(),
        code: Some(code),
    }
}

fn site_of(s: &str) -> ApiResult<Site> {
    Ok(Site::parse(s)?)
}

/// `/api/models-web/img?u=<url>&w=<px>`.
fn proxied(url: &str, w: u32) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("u", url);
    q.append_pair("w", &w.to_string());
    format!("/api/models-web/img?{}", q.finish())
}

fn proxy_opt(u: &mut Option<String>, w: u32) {
    if let Some(x) = u.as_mut() {
        *x = proxied(x, w);
    }
}

fn proxy_card(c: &mut ModelCard) {
    proxy_opt(&mut c.cover, 480);
    proxy_opt(&mut c.designer.avatar, 96);
}

async fn mark_page(s: &AppState, site: Site, mut page: ModelPage) -> ApiResult<ModelPage> {
    let ids: Vec<String> = page.items.iter().map(|c| c.id.clone()).collect();
    let have = import::imported_models(&s.foreman_db.pool, site, &ids).await?;
    for c in &mut page.items {
        c.in_library = have.contains(&c.id);
        proxy_card(c);
    }
    Ok(page)
}

pub async fn sites(State(s): State<AppState>) -> Json<Vec<SiteInfo>> {
    Json(
        Site::ALL
            .iter()
            .map(|site| s.models_web.source(*site).info())
            .collect(),
    )
}

pub async fn health(State(s): State<AppState>) -> Json<Vec<HostHealth>> {
    Json(s.models_web.web.health())
}

pub async fn home(
    State(s): State<AppState>,
    Path(site): Path<String>,
) -> ApiResult<Json<Vec<FeedRow>>> {
    let site = site_of(&site)?;
    Ok(Json(
        s.models_web.source(site).home().await.map_err(web_err)?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct CursorQuery {
    pub cursor: Option<String>,
}

pub async fn feed(
    State(s): State<AppState>,
    Path((site, key)): Path<(String, String)>,
    Query(q): Query<CursorQuery>,
) -> ApiResult<Json<ModelPage>> {
    let site = site_of(&site)?;
    let page = s
        .models_web
        .source(site)
        .feed(&key, q.cursor.as_deref())
        .await
        .map_err(web_err)?;
    Ok(Json(mark_page(&s, site, page).await?))
}

pub async fn categories(
    State(s): State<AppState>,
    Path(site): Path<String>,
) -> ApiResult<Json<Vec<Category>>> {
    let site = site_of(&site)?;
    Ok(Json(
        s.models_web
            .source(site)
            .categories()
            .await
            .map_err(web_err)?,
    ))
}

/// Search parameters as a query string (`licences` comma-separated).
#[derive(Debug, Deserialize)]
pub struct SearchParams {
    #[serde(default)]
    pub query: String,
    pub sort: Option<String>,
    pub category: Option<String>,
    pub licences: Option<String>,
    pub days: Option<u32>,
    pub cursor: Option<String>,
}

pub async fn search(
    State(s): State<AppState>,
    Path(site): Path<String>,
    Query(p): Query<SearchParams>,
) -> ApiResult<Json<ModelPage>> {
    let site = site_of(&site)?;
    let q = SearchQuery {
        query: p.query,
        sort: p.sort.filter(|x| !x.is_empty()),
        category: p.category.filter(|x| !x.is_empty()),
        licences: p
            .licences
            .map(|l| {
                l.split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        days: p.days,
        cursor: p.cursor.filter(|x| !x.is_empty()),
    };
    let page = s
        .models_web
        .source(site)
        .search(&q)
        .await
        .map_err(web_err)?;
    Ok(Json(mark_page(&s, site, page).await?))
}

pub async fn model(
    State(s): State<AppState>,
    Path((site, id)): Path<(String, String)>,
) -> ApiResult<Json<ModelDetail>> {
    let site = site_of(&site)?;
    let mut d = s
        .models_web
        .source(site)
        .detail(&id)
        .await
        .map_err(web_err)?;
    let have = import::imported_variants(&s.foreman_db.pool, site, &d.card.id).await?;
    d.card.in_library = !have.is_empty();
    for v in &mut d.variants {
        let at = have.get(v.id()).map(|(_, at)| at.clone());
        match v {
            Variant::Profile(p) => {
                p.imported_at = at;
                proxy_opt(&mut p.cover, 480);
                for plate in &mut p.plates {
                    proxy_opt(&mut plate.thumbnail, 240);
                }
            }
            Variant::File(f) => f.imported_at = at,
        }
    }
    proxy_card(&mut d.card);
    for i in &mut d.images {
        *i = proxied(i, 1200);
    }
    Ok(Json(d))
}

pub async fn reviews(
    State(s): State<AppState>,
    Path((site, id)): Path<(String, String)>,
    Query(q): Query<CursorQuery>,
) -> ApiResult<Json<ReviewPage>> {
    let site = site_of(&site)?;
    let mut page = s
        .models_web
        .source(site)
        .reviews(&id, q.cursor.as_deref())
        .await
        .map_err(web_err)?;
    for r in &mut page.items {
        proxy_opt(&mut r.author.avatar, 96);
        for i in &mut r.images {
            *i = proxied(i, 480);
        }
    }
    Ok(Json(page))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ResolveUrlRequest {
    pub url: String,
}

pub async fn resolve_url(
    State(s): State<AppState>,
    Json(req): Json<ResolveUrlRequest>,
) -> ApiResult<Json<ParsedModelUrl>> {
    let parsed =
        Site::of_url(&req.url).and_then(|site| s.models_web.source(site).parse_url(&req.url));
    parsed.map(Json).ok_or_else(|| ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        message: "Foreman can't open links from this site yet.".into(),
        code: Some("unknown_link"),
    })
}

#[derive(Debug, Deserialize)]
pub struct ImgQuery {
    pub u: String,
    pub w: Option<u32>,
}

pub async fn img(State(s): State<AppState>, Query(q): Query<ImgQuery>) -> ApiResult<Response> {
    let img = s.models_web.images.get(&q.u, q.w).await.map_err(web_err)?;
    Ok((
        [
            (header::CONTENT_TYPE, img.content_type),
            (header::CACHE_CONTROL, "private, max-age=604800".to_owned()),
        ],
        img.bytes,
    )
        .into_response())
}

#[derive(Debug, Deserialize, TS)]
#[ts(export, rename = "ModelImportRequest")]
pub struct ImportRequest {
    pub site: Site,
    pub model_id: String,
    /// Profiles (MakerWorld) or files (Printables). Empty on MakerWorld = the site's
    /// recommended profile.
    #[serde(default)]
    pub variant_ids: Vec<String>,
    /// MakerWorld: the Bambu account to download with (default: the one set for
    /// MakerWorld, else the first signed in).
    #[ts(type = "number | null")]
    pub account_id: Option<i64>,
    /// Import again even if these variants are already in the Library.
    #[serde(default)]
    pub again: bool,
}

/// A variant already in the Library.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AlreadyImported {
    pub variant_id: String,
    #[ts(type = "number")]
    pub entry_id: i64,
    pub imported_at: String,
}

#[derive(Debug, Serialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[ts(export, rename = "ModelImportOutcome")]
pub enum ImportOutcome {
    /// Import running; follow it with transfer events (`transfer.id`).
    Started {
        transfer: TransferInfo,
        /// Requested variants skipped because they are in the Library already.
        skipped: Vec<AlreadyImported>,
    },
    /// Everything asked for is in the Library already: offer Open.
    AlreadyInLibrary { entries: Vec<AlreadyImported> },
}

pub async fn start_import(
    State(s): State<AppState>,
    Json(req): Json<ImportRequest>,
) -> ApiResult<(StatusCode, Json<ImportOutcome>)> {
    let source = s.models_web.source(req.site);
    let detail = source.detail(&req.model_id).await.map_err(web_err)?;
    let mut wanted: Vec<String> = req.variant_ids.clone();
    wanted.dedup();
    if wanted.is_empty() {
        let pick = detail
            .default_variant
            .clone()
            .or_else(|| (detail.variants.len() == 1).then(|| detail.variants[0].id().to_owned()))
            .ok_or_else(|| {
                ApiError::new(StatusCode::BAD_REQUEST, "pick a profile or files to import")
            })?;
        wanted.push(pick);
    }
    if let Some(bad) = wanted
        .iter()
        .find(|w| !detail.variants.iter().any(|v| v.id() == w.as_str()))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("{bad} is not a profile or file of this model"),
        ));
    }
    let have = import::imported_variants(&s.foreman_db.pool, req.site, &detail.card.id).await?;
    let already: Vec<AlreadyImported> = wanted
        .iter()
        .filter_map(|w| {
            have.get(w).map(|(entry_id, at)| AlreadyImported {
                variant_id: w.clone(),
                entry_id: *entry_id,
                imported_at: at.clone(),
            })
        })
        .collect();
    if !req.again {
        wanted.retain(|w| !have.contains_key(w));
        if wanted.is_empty() {
            return Ok((
                StatusCode::OK,
                Json(ImportOutcome::AlreadyInLibrary { entries: already }),
            ));
        }
    }
    let account_id = match req.site {
        Site::Makerworld => {
            let id = match req.account_id {
                Some(id) => {
                    bambu_account::get(&s.foreman_db.pool, id).await?;
                    Some(id)
                }
                None => bambu_account::makerworld_account(&s.foreman_db.pool).await?,
            };
            if id.is_none() {
                return Err(ApiError {
                    status: StatusCode::CONFLICT,
                    message: "MakerWorld needs your Bambu account to download.".into(),
                    code: Some("needs_sign_in"),
                });
            }
            id
        }
        Site::Printables => None,
    };
    let transfer = crate::models_web::spawn_import(
        &s,
        ImportPlan {
            detail,
            variant_ids: wanted,
            account_id,
        },
    );
    Ok((
        StatusCode::ACCEPTED,
        Json(ImportOutcome::Started {
            transfer,
            skipped: if req.again { Vec::new() } else { already },
        }),
    ))
}

pub async fn makerworld_usage(State(s): State<AppState>) -> ApiResult<Json<Vec<MakerworldUsage>>> {
    Ok(Json(import::usage(&s.foreman_db.pool, Utc::now()).await?))
}

pub async fn library_source(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Option<LibrarySource>>> {
    Ok(Json(import::source_of(&s.foreman_db.pool, id).await?))
}
