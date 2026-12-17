//! Models tab (doc 24): the two site adapters, the image proxy, and the import job.
//!
//! Import (W4): mint the download link(s) only now, download into the Library temp
//! folder, move into `Library/Models/<Site>/<Title>/` (existing parse + thumbnail), and
//! write `library_source`. The job shows in the transfer list (cancel works there).
//! MakerWorld uses a Bambu Cloud account's token, read from the account store and never
//! sent to the frontend; its daily download limit is counted and honoured (W12): over
//! the limit, or after a limit refusal, the job waits as "Waiting for MakerWorld limit"
//! and goes on when the day turns. A captcha is never worked around.

use std::{
    path::PathBuf,
    sync::{atomic::AtomicU64, Arc},
    time::Duration,
};

use chrono::Utc;
use foreman_core::{
    bambu_cloud::{CloudError, Token},
    error::AppError,
    events::ServerEvent,
    models_web::{
        http::WebClient,
        images::{self, ImageProxy},
        import::{self, NewSource},
        makerworld::MakerWorld,
        printables::Printables,
        ModelDetail, ModelSource, Site, WebError,
    },
    repo::{attention, bambu_account, printables_account},
};
use tracing::{info, warn};

use crate::state::AppState;

/// Largest model download accepted.
const MAX_DOWNLOAD: u64 = 2 << 30;
/// How often a waiting import looks again (sign-in, limit).
const RECHECK: Duration = Duration::from_secs(30);
/// A job waiting for a sign-in gives up after a day.
const SIGNIN_WAIT_MAX: Duration = Duration::from_secs(24 * 60 * 60);

pub struct ModelsWeb {
    pub web: WebClient,
    /// Also the signed-in lists (collections, liked, downloaded), which only MakerWorld has.
    pub makerworld: Arc<MakerWorld>,
    /// Also the sign-in check for a person's Printables token.
    pub printables: Arc<Printables>,
    pub images: ImageProxy,
}

impl ModelsWeb {
    pub fn new(data_dir: &std::path::Path) -> Result<Self, AppError> {
        let web = WebClient::new()?;
        Ok(Self {
            makerworld: Arc::new(MakerWorld::new(web.clone())),
            printables: Arc::new(Printables::new(web.clone())),
            images: ImageProxy::new(
                web.clone(),
                data_dir.join("cache").join("models-web-img"),
                images::DEFAULT_MAX_BYTES,
            ),
            web,
        })
    }

    /// Given adapters (fake sites in tests).
    pub fn with_sources(
        web: WebClient,
        makerworld: Arc<MakerWorld>,
        printables: Arc<Printables>,
        images: ImageProxy,
    ) -> Self {
        Self {
            web,
            makerworld,
            printables,
            images,
        }
    }

    pub fn source(&self, site: Site) -> Arc<dyn ModelSource> {
        match site {
            Site::Makerworld => Arc::clone(&self.makerworld) as Arc<dyn ModelSource>,
            Site::Printables => Arc::clone(&self.printables) as Arc<dyn ModelSource>,
        }
    }
}

/// What the import should fetch.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub detail: ModelDetail,
    pub variant_ids: Vec<String>,
    /// MakerWorld: the Bambu account whose token downloads.
    pub account_id: Option<i64>,
    /// The person importing: Printables downloads with their own Printables sign-in.
    pub user_id: Option<i64>,
}

/// The Attention item kind for one person's Printables sign-in.
fn printables_kind(user_id: Option<i64>) -> String {
    format!("printables_sign_in:{}", user_id.unwrap_or(0))
}

const PRINTABLES_EXPIRED: &str =
    "Your Printables sign-in has expired; sign in again (My account \u{2192} Printables)";

/// "Sign in to Printables again", for that person only (doc 24 W6b).
pub(crate) async fn raise_printables_item(s: &AppState, user_id: Option<i64>) {
    let kind = printables_kind(user_id);
    let body = "Printables no longer accepts your sign-in, so Printables imports stop. \
                Sign in again under My account \u{2192} Printables.";
    match attention::raise_for(
        &s.foreman_db.pool,
        None,
        &kind,
        "Sign in to Printables again",
        Some(body),
        user_id,
    )
    .await
    {
        Ok(Some(r)) => {
            let item = foreman_core::events::AttentionItemEvent {
                id: r.item.id,
                printer_id: None,
                kind,
                title: r.item.title,
                body: r.item.body,
            };
            let _ = s
                .bus_tx
                .send(ServerEvent::attention_raised(r.created, item));
        }
        Ok(None) => {}
        Err(e) => warn!("models web: could not raise the Printables sign-in item: {e}"),
    }
}

/// A new sign-in: the "sign in again" item goes.
pub(crate) async fn clear_printables_item(s: &AppState, user_id: Option<i64>) {
    match attention::clear_open(&s.foreman_db.pool, None, &printables_kind(user_id)).await {
        Ok(Some(id)) => {
            let _ = s.bus_tx.send(ServerEvent::AttentionCleared {
                item_id: id,
                printer_id: None,
            });
        }
        Ok(None) => {}
        Err(e) => warn!("models web: could not clear the Printables sign-in item: {e}"),
    }
}

/// The person's Printables token for an import. An expired one raises their item.
async fn printables_token(s: &AppState, user_id: Option<i64>) -> Result<Token, String> {
    let pool = &s.foreman_db.pool;
    let Some(signed) = printables_account::get(pool, user_id)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Err("Sign in to Printables to import (My account \u{2192} Printables)".into());
    };
    if !signed.usable(Utc::now()) {
        raise_printables_item(s, user_id).await;
        return Err(PRINTABLES_EXPIRED.into());
    }
    let sealed = printables_account::sealed_token(pool, user_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Sign in to Printables to import".to_owned())?;
    s.secrets
        .open(&sealed)
        .map(Token::new)
        .map_err(|e| e.to_string())
}

/// Printables refused a download although a token was sent: ask it whether the sign-in
/// still works. Only a refused check marks it and raises the item.
async fn printables_refused(s: &AppState, user_id: Option<i64>, token: &Token) -> String {
    match s.models_web.printables.check_token(token).await {
        Err(WebError::TokenRejected(_)) => {
            match printables_account::mark_rejected(&s.foreman_db.pool, user_id).await {
                Ok(true) => info!(user_id, "models web: Printables refused a sign-in"),
                Ok(false) => {}
                Err(e) => warn!("models web: could not mark the Printables sign-in: {e}"),
            }
            raise_printables_item(s, user_id).await;
            PRINTABLES_EXPIRED.into()
        }
        _ => "Printables refused the download; open the model on Printables".into(),
    }
}

/// Removes the temp file if the job stops early (also when cancelled).
struct TmpFile(PathBuf);

impl Drop for TmpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Start an import: listed with the transfers right away, run in the background.
pub fn spawn_import(s: &AppState, plan: ImportPlan) -> foreman_core::events::TransferInfo {
    let site = plan.detail.card.site;
    let folder = import::folder_for(site, &plan.detail.card.title);
    let (info, progress) = s.transfers.begin_external(
        &plan.detail.card.title,
        "import",
        &format!("{} → Library", site.label()),
        &folder,
    );
    let id = info.id.clone();
    let st = s.clone();
    let handle = tokio::spawn(async move {
        let result = run_import(&st, &id, &plan, &folder, &progress).await;
        match &result {
            Ok(_) => {
                info!(site = site.as_str(), model = %plan.detail.card.id, "models web: imported")
            }
            Err(e) => {
                warn!(site = site.as_str(), model = %plan.detail.card.id, error = %e, "models web: import failed")
            }
        }
        st.transfers.external_finish(&id, result);
    });
    s.transfers
        .set_external_abort(&info.id, handle.abort_handle());
    info
}

fn waiting(s: &AppState, id: &str, note: String) {
    s.transfers.external_update(id, |i| {
        i.state = foreman_core::events::TransferState::Queued;
        i.note = Some(note);
    });
}

fn running(s: &AppState, id: &str, total: u64) {
    s.transfers.external_update(id, |i| {
        i.state = foreman_core::events::TransferState::Running;
        i.note = None;
        if total > 0 {
            i.bytes_total = total;
        }
    });
}

async fn sleep_until(t: chrono::DateTime<Utc>) {
    let wait = (t - Utc::now()).to_std().unwrap_or_default() + Duration::from_secs(5);
    tokio::time::sleep(wait.min(Duration::from_secs(6 * 60 * 60))).await;
}

/// The account's token, waiting (as "Waiting for sign-in") while it has none or Bambu
/// rejected it.
async fn token_for(s: &AppState, job: &str, account_id: i64) -> Result<Token, String> {
    let started = std::time::Instant::now();
    loop {
        let acct = bambu_account::get(&s.foreman_db.pool, account_id)
            .await
            .map_err(|e| e.to_string())?;
        if acct.token_rejected_at.is_none() {
            if let Ok((_, t)) = crate::api::bambu_accounts::account_token(s, account_id).await {
                return Ok(t);
            }
        }
        if started.elapsed() > SIGNIN_WAIT_MAX {
            return Err(format!(
                "Bambu account \u{201c}{}\u{201d} was not signed in again within a day",
                acct.label
            ));
        }
        waiting(
            s,
            job,
            format!(
                "Waiting for sign-in (Bambu account \u{201c}{}\u{201d})",
                acct.label
            ),
        );
        tokio::time::sleep(RECHECK).await;
    }
}

/// MakerWorld said "log in" although a token was sent. Only a 401 from Bambu's own
/// profile call marks the token dead (that stops the account's cloud connection and
/// raises its Attention item); otherwise the import just fails.
pub(crate) async fn check_refused_token(s: &AppState, account_id: i64, token: &Token) -> String {
    let region = match bambu_account::get(&s.foreman_db.pool, account_id).await {
        Ok(a) => a.region,
        Err(e) => return e.to_string(),
    };
    match s.bambu.cloud().profile(region, token).await {
        Err(e @ CloudError::Unauthorized(_)) => {
            crate::api::bambu_accounts::record_call_failure(s, account_id, &e).await;
            "the Bambu account's token was rejected; sign in again".into()
        }
        _ => "MakerWorld refused the download for this Bambu account; try again later or open the model on MakerWorld".into(),
    }
}

async fn raise_limit_item(s: &AppState, account_id: i64, today: i64, filled: bool, until: &str) {
    let (label, owner) = bambu_account::get(&s.foreman_db.pool, account_id)
        .await
        .map(|a| (a.label, a.user_id))
        .unwrap_or_else(|_| (format!("#{account_id}"), None));
    let personal = owner.is_some();
    let title = format!("MakerWorld download limit reached (\u{201c}{label}\u{201d})");
    let mut body = format!(
        "MakerWorld refused a download after {today} models today. Imports wait and go on after {until}."
    );
    if filled {
        let place = if personal {
            "My account → Bambu account"
        } else {
            "Settings → Integrations → Bambu Cloud"
        };
        body.push_str(&format!(
            " Foreman now keeps this account to {today} a day ({place})."
        ));
    }
    let kind = format!("makerworld_limit:{account_id}");
    // A personal account's limit is its owner's business only.
    match attention::raise_for(&s.foreman_db.pool, None, &kind, &title, Some(&body), owner).await {
        Ok(Some(r)) => {
            let item = foreman_core::events::AttentionItemEvent {
                id: r.item.id,
                printer_id: None,
                kind,
                title: r.item.title,
                body: r.item.body,
            };
            let _ = s
                .bus_tx
                .send(ServerEvent::attention_raised(r.created, item));
        }
        Ok(None) => {}
        Err(e) => warn!(
            account_id,
            "models web: could not raise the limit item: {e}"
        ),
    }
}

async fn run_import(
    s: &AppState,
    job: &str,
    plan: &ImportPlan,
    folder: &str,
    progress: &Arc<AtomicU64>,
) -> Result<Option<String>, String> {
    let site = plan.detail.card.site;
    let source = s.models_web.source(site);
    let model_id = plan.detail.card.id.clone();

    // 1. Links, minted now (they live minutes). MakerWorld waits for its limit first.
    let (files, account) = loop {
        let mut token = None;
        if let (Site::Makerworld, Some(acct)) = (site, plan.account_id) {
            if let Some(until) = import::must_wait(&s.foreman_db.pool, acct, &model_id, Utc::now())
                .await
                .map_err(|e| e.to_string())?
            {
                waiting(
                    s,
                    job,
                    format!(
                        "Waiting for MakerWorld limit (until {} UTC)",
                        until.format("%H:%M")
                    ),
                );
                sleep_until(until).await;
                continue;
            }
            token = Some(token_for(s, job, acct).await?);
        }
        if site == Site::Printables {
            token = Some(printables_token(s, plan.user_id).await?);
        }
        running(s, job, 0);
        match source
            .resolve_download(&model_id, &plan.variant_ids, token.as_ref())
            .await
        {
            Ok(f) => break (f, plan.account_id),
            Err(WebError::LimitReached(m)) => {
                let Some(acct) = plan.account_id else {
                    return Err(m);
                };
                let (today, filled, until) =
                    import::limit_refused(&s.foreman_db.pool, acct, Utc::now())
                        .await
                        .map_err(|e| e.to_string())?;
                warn!(
                    account_id = acct,
                    today, "models web: MakerWorld download limit reached"
                );
                raise_limit_item(
                    s,
                    acct,
                    today,
                    filled,
                    &until.format("%Y-%m-%d %H:%M UTC").to_string(),
                )
                .await;
                continue;
            }
            Err(WebError::TokenRejected(_) | WebError::Challenge(_))
                if site == Site::Printables && token.is_some() =>
            {
                let Some(t) = token.as_ref() else {
                    return Err(PRINTABLES_EXPIRED.into());
                };
                return Err(printables_refused(s, plan.user_id, t).await);
            }
            Err(WebError::TokenRejected(_)) => {
                let (Some(acct), Some(t)) = (plan.account_id, token.as_ref()) else {
                    return Err("MakerWorld needs your Bambu account to download".into());
                };
                return Err(check_refused_token(s, acct, t).await);
            }
            Err(e) => return Err(e.to_string()),
        }
    };

    // 2. Download each file, then move it into the Library.
    let total: u64 = files.iter().filter_map(|f| f.size).sum();
    running(s, job, total);
    let mut done_bytes = 0u64;
    let mut first_path = None;
    let mut counted = false;
    for f in &files {
        let tmp = TmpFile(
            s.library
                .tmp_dir()
                .join(format!("models-web-{}.part", uuid::Uuid::new_v4())),
        );
        let file_progress = AtomicU64::new(0);
        let fetch = s
            .models_web
            .web
            .download(&f.url, &tmp.0, MAX_DOWNLOAD, &file_progress);
        tokio::pin!(fetch);
        let mut tick = tokio::time::interval(Duration::from_millis(300));
        let size = loop {
            tokio::select! {
                r = &mut fetch => break r.map_err(|e| e.to_string())?,
                _ = tick.tick() => {
                    progress.store(done_bytes + file_progress.load(std::sync::atomic::Ordering::Relaxed), std::sync::atomic::Ordering::Relaxed);
                    s.transfers.external_update(job, |_| {});
                }
            }
        };
        done_bytes += size;
        progress.store(done_bytes, std::sync::atomic::Ordering::Relaxed);
        let name = import::file_name_for(
            &f.file_name,
            &format!("{}.3mf", f.variant_id.replace(':', "-")),
        );
        if name.to_ascii_lowercase().ends_with(".3mf") && !starts_with_zip(&tmp.0) {
            return Err(format!(
                "{name} is not a 3MF file (the site sent something else)"
            ));
        }
        let entry = s
            .library
            .add_file(folder, &name, &tmp.0)
            .await
            .map_err(|e| e.to_string())?;
        import::record_source(
            &s.foreman_db.pool,
            entry.id,
            &NewSource::from_detail(&plan.detail, &f.variant_id),
        )
        .await
        .map_err(|e| e.to_string())?;
        if let (Site::Makerworld, Some(acct), false) = (site, account, counted) {
            counted = true;
            if let Err(e) =
                import::record_download(&s.foreman_db.pool, acct, &model_id, Utc::now()).await
            {
                warn!(
                    account_id = acct,
                    "models web: could not count the download: {e}"
                );
            }
        }
        first_path.get_or_insert(entry.path.clone());
        info!(path = %entry.path, size, "models web: file imported");
    }
    if let Some(p) = &first_path {
        let p = p.clone();
        s.transfers.external_update(job, |i| i.dest_path = p);
    }
    Ok(Some(format!(
        "{} in the Library ({})",
        plan.detail.card.title,
        if files.len() == 1 {
            "1 file".to_owned()
        } else {
            format!("{} files", files.len())
        }
    )))
}

fn starts_with_zip(path: &std::path::Path) -> bool {
    use std::io::Read as _;
    let mut b = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok()
        && &b == b"PK"
}
