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
//! - `GET  /api/models-web/makerworld/usage` — `{own, is_default, owner, today, limit,
//!   blocked_until}` for the caller's own accounts, the MakerWorld default, and every
//!   shared account for people who manage them
//! - `GET  /api/models-web/makerworld/mine/collections` — the caller's MakerWorld collections
//! - `GET  /api/models-web/makerworld/mine/collections/{id}?cursor=` — one collection's models
//! - `GET  /api/models-web/makerworld/mine/{liked|downloaded}?cursor=`
//! - `GET  /api/settings/models-web` — `{makerworld_default, makerworld_choices}`
//! - `PUT  /api/settings/models-web` — `{makerworld_default: id | null}` (system settings)
//! - `GET  /api/library/files/{id}/source` — where an imported file came from (W8)
//!
//! Which Bambu account a MakerWorld download uses (doc 24 W6a): the caller's own (My
//! account), else the MakerWorld default an admin designated (a shared account, or the
//! admin's own as an opt-in); with neither, Import asks them to sign in. The `mine` lists
//! use the caller's own account only, never the default.
//! Image URLs in answers are rewritten to the proxy; tokens never leave the server.

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use chrono::Utc;
use foreman_core::{
    bambu_cloud::Token,
    error::AppError,
    events::TransferInfo,
    models_web::{
        http::HostHealth,
        import::{self, LibrarySource, MakerworldUsage},
        makerworld::{MyCollection, MyList},
        Category, FeedRow, ModelCard, ModelDetail, ModelPage, ParsedModelUrl, ReviewPage,
        SearchQuery, Site, SiteInfo, Variant, WebError,
    },
    permissions::Permission,
    repo::{
        bambu_account::{self, MakerworldPick},
        printables_account,
    },
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ssh::{ApiError, ApiResult};
use crate::{auth::AuthCtx, models_web::ImportPlan, state::AppState};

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

fn conflict(message: &str, code: &'static str) -> ApiError {
    ApiError {
        status: StatusCode::CONFLICT,
        message: message.into(),
        code: Some(code),
    }
}

/// May see and name every shared account: they manage them (or no people are set up).
fn manages_shared(ctx: &AuthCtx) -> bool {
    ctx.user_id.is_none() || ctx.can(Permission::PrinterManage)
}

/// The MakerWorld default's id, if one is designated.
async fn default_id(s: &AppState) -> ApiResult<Option<i64>> {
    Ok(bambu_account::makerworld_default(&s.foreman_db.pool)
        .await?
        .map(|a| a.id))
}

/// The account a MakerWorld download uses for this caller (doc 24 W6a): their own, else
/// the MakerWorld default an admin designated.
async fn pick_account(s: &AppState, ctx: &AuthCtx) -> ApiResult<i64> {
    let pool = &s.foreman_db.pool;
    match bambu_account::makerworld_account_for(pool, ctx.user_id).await? {
        MakerworldPick::Own(id) | MakerworldPick::Default(id) => Ok(id),
        MakerworldPick::OwnSignedOut => Err(conflict(
            "Your Bambu account needs signing in again (My account).",
            "own_account_signed_out",
        )),
        MakerworldPick::DefaultSignedOut => Err(conflict(
            "The MakerWorld default account needs signing in again: ask an admin, or add \
             your own Bambu account under My account.",
            "default_signed_out",
        )),
        MakerworldPick::None => Err(conflict(
            "MakerWorld needs a Bambu account to download: add yours under My account.",
            "needs_sign_in",
        )),
    }
}

/// An account the caller named: their own, the MakerWorld default, or a shared one they
/// manage.
async fn usable_account(s: &AppState, ctx: &AuthCtx, id: i64) -> ApiResult<i64> {
    let a = bambu_account::get(&s.foreman_db.pool, id).await?;
    let ok = match a.user_id {
        Some(owner) => ctx.user_id == Some(owner),
        None => manages_shared(ctx),
    } || default_id(s).await? == Some(id);
    if !ok {
        return Err(AppError::NotFound(format!("Bambu account {id}")).into());
    }
    Ok(id)
}

/// Printables downloads need the caller's own Printables sign-in (doc 24 W6b). Without
/// one the Models tab stays browse-only ("Open on Printables").
async fn printables_ready(s: &AppState, ctx: &AuthCtx) -> ApiResult<()> {
    match printables_account::get(&s.foreman_db.pool, ctx.user_id).await? {
        None => Err(conflict(
            "Sign in to Printables to import (My account \u{2192} Printables).",
            "needs_sign_in",
        )),
        Some(p) if !p.usable(Utc::now()) => {
            crate::models_web::raise_printables_item(s, ctx.user_id).await;
            Err(conflict(
                "Your Printables sign-in has expired; sign in again (My account \u{2192} Printables).",
                "printables_signed_out",
            ))
        }
        Some(_) => Ok(()),
    }
}

pub async fn start_import(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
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
        Site::Makerworld => Some(match req.account_id {
            Some(id) => usable_account(&s, &ctx, id).await?,
            None => pick_account(&s, &ctx).await?,
        }),
        Site::Printables => {
            printables_ready(&s, &ctx).await?;
            None
        }
    };
    let transfer = crate::models_web::spawn_import(
        &s,
        ImportPlan {
            detail,
            variant_ids: wanted,
            account_id,
            user_id: ctx.user_id,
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

#[derive(Debug, Deserialize)]
pub struct HandDownloadQuery {
    pub model_id: String,
}

/// What a hand download brought into the Library.
#[derive(Debug, Serialize, TS)]
#[ts(export, rename = "ModelHandImport")]
pub struct HandImport {
    pub folder: String,
    pub entries: Vec<foreman_core::domain::LibraryEntry>,
}

/// `POST /api/models-web/printables/hand-import?model_id=<id>` (multipart `file` parts;
/// doc 24 W6d): files the person downloaded from the model's page on printables.com in
/// the desktop app's window. They go where a Printables import goes, with the model's
/// source and licence; a "Download all" `.zip` is unpacked. No Printables sign-in is
/// needed: Foreman downloaded nothing itself.
pub async fn printables_hand_import(
    State(s): State<AppState>,
    Query(q): Query<HandDownloadQuery>,
    mp: axum::extract::Multipart,
) -> ApiResult<(StatusCode, Json<HandImport>)> {
    let detail = s
        .models_web
        .source(Site::Printables)
        .detail(&q.model_id)
        .await
        .map_err(web_err)?;
    let uploaded = super::library::spool_files(&s, mp)
        .await
        .map_err(|e| ApiError::new(e.0, e.1))?;
    if uploaded.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "no file in the upload",
        ));
    }
    // Unpack archives; everything else is taken as it is.
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut failed: Option<ApiError> = None;
    for (name, tmp) in uploaded {
        if failed.is_some() || !name.to_ascii_lowercase().ends_with(".zip") {
            files.push((name, tmp));
            continue;
        }
        let into = s.library.tmp_dir().to_path_buf();
        let zip = tmp.clone();
        let unpacked = tokio::task::spawn_blocking(move || import::unpack_zip(&zip, &into)).await;
        let _ = tokio::fs::remove_file(&tmp).await;
        match unpacked {
            Ok(Ok(inner)) => files.extend(inner),
            Ok(Err(e)) => failed = Some(e.into()),
            Err(e) => failed = Some(AppError::Internal(e.to_string()).into()),
        }
    }
    if let Some(e) = failed {
        for (_, p) in &files {
            let _ = tokio::fs::remove_file(p).await;
        }
        return Err(e);
    }
    let folder = import::folder_for(Site::Printables, &detail.card.title);
    let mut entries = Vec::new();
    let mut pending = files.into_iter();
    while let Some((name, tmp)) = pending.next() {
        let size = tokio::fs::metadata(&tmp).await.ok().map(|m| m.len());
        let variant = import::variant_for_file(&detail, &name, size);
        let file_name = import::file_name_for(&name, "printables-file");
        let added = s.library.add_file(&folder, &file_name, &tmp).await;
        let entry = match added {
            Ok(e) => e,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                for (_, rest) in pending {
                    let _ = tokio::fs::remove_file(&rest).await;
                }
                return Err(e.into());
            }
        };
        import::record_source(
            &s.foreman_db.pool,
            entry.id,
            &import::NewSource::from_detail(&detail, &variant),
        )
        .await?;
        tracing::info!(path = %entry.path, "models web: hand-downloaded file imported");
        entries.push(entry);
    }
    Ok((StatusCode::CREATED, Json(HandImport { folder, entries })))
}

/// `GET /api/models-web/makerworld/usage`: the caller's own accounts, the MakerWorld
/// default (named by its owner when it is someone's personal account), and every shared
/// account for people who manage them. Other people's accounts never show.
pub async fn makerworld_usage(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<Vec<MakerworldUsage>>> {
    let default = default_id(&s).await?;
    Ok(Json(
        import::usage(
            &s.foreman_db.pool,
            Utc::now(),
            ctx.user_id,
            default,
            manages_shared(&ctx),
        )
        .await?,
    ))
}

/// A Bambu account as the MakerWorld default setting shows it. Never the token.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct MakerworldDefaultAccount {
    #[ts(type = "number")]
    pub account_id: i64,
    pub label: String,
    /// Someone's own account (else a shared one).
    pub personal: bool,
    /// Whose own account it is (display name, else username).
    pub owner: Option<String>,
    /// A token is stored and Bambu has not refused it.
    pub signed_in: bool,
}

/// Models tab settings (`GET /api/settings/models-web`).
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ModelsWebSettings {
    /// The MakerWorld default account (doc 24 W6a): people without their own Bambu account
    /// import from MakerWorld with it; with none, they are asked to sign in. An admin picks
    /// a shared account, or their own (only its owner can offer it). Downloads through a
    /// personal default count against that person's MakerWorld daily limit.
    pub makerworld_default: Option<MakerworldDefaultAccount>,
    /// Accounts the caller may designate: the shared ones and their own. Empty for people
    /// who may not change system settings.
    pub makerworld_choices: Vec<MakerworldDefaultAccount>,
}

/// `PUT /api/settings/models-web` (system settings).
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ModelsWebSettingsUpdate {
    /// Account id, or `null` for no default.
    #[ts(type = "number | null")]
    pub makerworld_default: Option<i64>,
}

async fn default_view(
    s: &AppState,
    a: bambu_account::BambuAccount,
) -> ApiResult<MakerworldDefaultAccount> {
    let owner = match a.user_id {
        Some(uid) => foreman_core::users::get(&s.foreman_db.pool, uid)
            .await?
            .map(|u| {
                if u.display_name.is_empty() {
                    u.username
                } else {
                    u.display_name
                }
            }),
        None => None,
    };
    Ok(MakerworldDefaultAccount {
        account_id: a.id,
        personal: a.user_id.is_some(),
        signed_in: a.has_token && a.token_rejected_at.is_none(),
        label: a.label,
        owner,
    })
}

pub async fn get_settings(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<ModelsWebSettings>> {
    let pool = &s.foreman_db.pool;
    let makerworld_default = match bambu_account::makerworld_default(pool).await? {
        Some(a) => Some(default_view(&s, a).await?),
        None => None,
    };
    let mut makerworld_choices = Vec::new();
    if ctx.can(Permission::SettingsSystem) {
        let mut accounts = bambu_account::list_owned(pool, None).await?;
        if let Some(uid) = ctx.user_id {
            accounts.extend(bambu_account::list_owned(pool, Some(uid)).await?);
        }
        for a in accounts {
            makerworld_choices.push(default_view(&s, a).await?);
        }
    }
    Ok(Json(ModelsWebSettings {
        makerworld_default,
        makerworld_choices,
    }))
}

pub async fn put_settings(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(req): Json<ModelsWebSettingsUpdate>,
) -> ApiResult<Json<ModelsWebSettings>> {
    bambu_account::set_makerworld_default(&s.foreman_db.pool, req.makerworld_default, ctx.user_id)
        .await
        .map_err(|e| match e {
            // Someone else's personal account is not theirs to see: answer as if missing,
            // like the account routes do.
            AppError::Forbidden(_) => ApiError::new(
                StatusCode::NOT_FOUND,
                "no such Bambu account among the shared ones and yours",
            ),
            other => other.into(),
        })?;
    tracing::info!(
        account_id = req.makerworld_default,
        by = ctx.user_id,
        "models web: MakerWorld default account changed"
    );
    get_settings(State(s), Extension(ctx)).await
}

/// The caller's own signed-in account and its token, for their own MakerWorld lists.
/// Never a shared account: these lists are personal.
async fn own_token(s: &AppState, ctx: &AuthCtx) -> ApiResult<(i64, Token)> {
    let pool = &s.foreman_db.pool;
    let Some(uid) = ctx.user_id else {
        return Err(conflict(
            "Sign in as a person to see your MakerWorld lists.",
            "no_own_account",
        ));
    };
    let Some(id) = bambu_account::own_makerworld_account(pool, Some(uid)).await? else {
        return Err(if bambu_account::has_own_account(pool, uid).await? {
            conflict(
                "Your Bambu account needs signing in again (My account).",
                "own_account_signed_out",
            )
        } else {
            conflict(
                "Add your own Bambu account under My account to see your MakerWorld lists.",
                "no_own_account",
            )
        });
    };
    let (_, token) = crate::api::bambu_accounts::account_token(s, id).await?;
    Ok((id, token))
}

/// A MakerWorld refusal on the caller's own token: check it with Bambu (a dead token is
/// marked so My account shows "sign in again"), then answer.
async fn mine_err(s: &AppState, id: i64, token: &Token, e: WebError) -> ApiError {
    if matches!(e, WebError::TokenRejected(_)) {
        let msg = crate::models_web::check_refused_token(s, id, token).await;
        return conflict(&msg, "token_rejected");
    }
    web_err(e)
}

/// `GET /api/models-web/makerworld/mine/collections`: the caller's MakerWorld collections.
pub async fn my_collections(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<Vec<MyCollection>>> {
    let (id, token) = own_token(&s, &ctx).await?;
    let mut cols = match s.models_web.makerworld.my_collections(&token).await {
        Ok(c) => c,
        Err(e) => return Err(mine_err(&s, id, &token, e).await),
    };
    for c in &mut cols {
        for u in &mut c.covers {
            *u = proxied(u, 240);
        }
    }
    Ok(Json(cols))
}

/// `GET /api/models-web/makerworld/mine/collections/{id}?cursor=`: one collection's models.
pub async fn my_collection(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(collection): Path<String>,
    Query(q): Query<CursorQuery>,
) -> ApiResult<Json<ModelPage>> {
    let (id, token) = own_token(&s, &ctx).await?;
    let page = match s
        .models_web
        .makerworld
        .collection(&collection, q.cursor.as_deref(), &token)
        .await
    {
        Ok(p) => p,
        Err(e) => return Err(mine_err(&s, id, &token, e).await),
    };
    Ok(Json(mark_page(&s, Site::Makerworld, page).await?))
}

/// `GET /api/models-web/makerworld/mine/{list}?cursor=`: `liked` or `downloaded`.
pub async fn my_list(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Path(list): Path<String>,
    Query(q): Query<CursorQuery>,
) -> ApiResult<Json<ModelPage>> {
    let list = match list.as_str() {
        "liked" => MyList::Liked,
        "downloaded" => MyList::Downloaded,
        other => {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                format!("no MakerWorld list {other:?} (liked, downloaded, collections)"),
            ))
        }
    };
    let (id, token) = own_token(&s, &ctx).await?;
    let page = match s
        .models_web
        .makerworld
        .my_list(list, q.cursor.as_deref(), &token)
        .await
    {
        Ok(p) => p,
        Err(e) => return Err(mine_err(&s, id, &token, e).await),
    };
    Ok(Json(mark_page(&s, Site::Makerworld, page).await?))
}

pub async fn library_source(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Option<LibrarySource>>> {
    Ok(Json(import::source_of(&s.foreman_db.pool, id).await?))
}

/// `GET|PUT|DELETE /api/me/printables`: the caller's own Printables sign-in. Never the
/// token itself.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PrintablesStatus {
    /// Stored, with when it expires (if the token says) and whether Printables refused it.
    pub sign_in: Option<printables_account::PrintablesSignIn>,
    /// Imports can use it now.
    pub usable: bool,
}

/// `PUT /api/me/printables`: a token from the desktop sign-in window or pasted.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PrintablesSignInRequest {
    /// The printables.com sign-in token (the `auth.access_token` cookie); a `Bearer `
    /// prefix and cookie encoding are fine.
    pub token: String,
}

fn bad(message: &str, code: &'static str) -> ApiError {
    ApiError {
        status: StatusCode::BAD_REQUEST,
        message: message.into(),
        code: Some(code),
    }
}

async fn printables_view(s: &AppState, user_id: Option<i64>) -> ApiResult<PrintablesStatus> {
    let sign_in = printables_account::get(&s.foreman_db.pool, user_id).await?;
    Ok(PrintablesStatus {
        usable: sign_in.as_ref().is_some_and(|p| p.usable(Utc::now())),
        sign_in,
    })
}

pub async fn printables_status(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<PrintablesStatus>> {
    Ok(Json(printables_view(&s, ctx.user_id).await?))
}

/// Check the token with Printables (one `me` query), then keep it sealed for this person.
pub async fn printables_sign_in(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
    Json(req): Json<PrintablesSignInRequest>,
) -> ApiResult<Json<PrintablesStatus>> {
    use foreman_core::models_web::printables::{clean_token, token_expiry};
    let Some(clean) = clean_token(&req.token) else {
        return Err(bad(
            "That does not look like a Printables sign-in token.",
            "invalid_token",
        ));
    };
    let expires_at = token_expiry(&clean);
    if expires_at.is_some_and(|e| e <= Utc::now()) {
        return Err(bad(
            "This sign-in has expired already; copy a fresh one from printables.com.",
            "token_expired",
        ));
    }
    let token = Token::new(clean);
    match s.models_web.printables.check_token(&token).await {
        Ok(()) => {}
        Err(WebError::TokenRejected(_)) => {
            return Err(bad(
                "Printables did not accept this sign-in; copy a fresh one.",
                "token_rejected",
            ))
        }
        Err(e) => return Err(web_err(e)),
    }
    let sealed = s.secrets.seal(token.expose())?;
    printables_account::set(&s.foreman_db.pool, ctx.user_id, &sealed, expires_at).await?;
    crate::models_web::clear_printables_item(&s, ctx.user_id).await;
    tracing::info!(user_id = ctx.user_id, expires_at = ?expires_at, "models web: Printables sign-in saved");
    Ok(Json(printables_view(&s, ctx.user_id).await?))
}

pub async fn printables_sign_out(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<StatusCode> {
    printables_account::remove(&s.foreman_db.pool, ctx.user_id).await?;
    crate::models_web::clear_printables_item(&s, ctx.user_id).await;
    tracing::info!(user_id = ctx.user_id, "models web: Printables signed out");
    Ok(StatusCode::NO_CONTENT)
}
