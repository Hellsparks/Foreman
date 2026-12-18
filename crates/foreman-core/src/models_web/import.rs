//! Import bookkeeping (doc 24 W4, W8, W12): where Library files came from, and how many
//! models each Bambu account downloaded from MakerWorld today.
//!
//! The download job itself lives in the server (it needs the event bus and the transfer
//! list); this module is the store and the rules.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveTime, Utc};
use serde::Serialize;
use sqlx::{Row as _, SqlitePool};
use ts_rs::TS;

use super::{licence, ModelDetail, Site};
use crate::error::AppError;

/// Days of MakerWorld download history kept.
const KEEP_DAYS: i64 = 30;

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// `Models/<Site>/<title>`: the Library folder an import lands in. The title is made
/// safe as one path component.
pub fn folder_for(site: Site, title: &str) -> String {
    let mut clean: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    clean = clean
        .trim_matches(|c: char| c == '.' || c == ' ')
        .to_owned();
    if clean.starts_with(".foreman-") {
        clean = clean.trim_start_matches('.').to_owned();
    }
    if clean.chars().count() > 80 {
        clean = clean
            .chars()
            .take(80)
            .collect::<String>()
            .trim_end()
            .to_owned();
    }
    if clean.is_empty() {
        clean = "Untitled".into();
    }
    format!("Models/{}/{clean}", site.label())
}

/// A file name from the site, made safe (`Cable clips (A1 mini).3mf`).
pub fn file_name_for(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .chars()
        .map(|c| {
            if c.is_control() || ":*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_owned();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned.chars().take(200).collect()
    }
}

/// The model file a file downloaded by hand is (doc 24 W6d): the variant with the same
/// name (case ignored), else the only one of that size, else `upload:<name>`.
pub fn variant_for_file(d: &ModelDetail, name: &str, size: Option<u64>) -> String {
    let files: Vec<&super::FileVariant> = d
        .variants
        .iter()
        .filter_map(|v| match v {
            super::Variant::File(f) => Some(f),
            super::Variant::Profile(_) => None,
        })
        .collect();
    if let Some(f) = files.iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
        return f.id.clone();
    }
    if let Some(size) = size {
        let same: Vec<_> = files
            .iter()
            .filter(|f| f.size_bytes == Some(size))
            .collect();
        if let [one] = same.as_slice() {
            return one.id.clone();
        }
    }
    format!("upload:{name}")
}

/// Most files taken out of one downloaded archive, and their total size.
const UNZIP_MAX_FILES: usize = 500;
const UNZIP_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// A `.zip` the person downloaded ("Download all"): its files, each written to a new
/// temp file in `into` (names as in the archive, folders dropped; system junk skipped).
/// The caller owns the temp files.
pub fn unpack_zip(
    zip: &std::path::Path,
    into: &std::path::Path,
) -> Result<Vec<(String, std::path::PathBuf)>, AppError> {
    let bad = |e: String| AppError::InvalidInput(format!("Could not open the download: {e}"));
    let file = std::fs::File::open(zip).map_err(|e| bad(e.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
    let mut out: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut total = 0u64;
    let result = (|| {
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| bad(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let full = entry.name().map_err(|e| bad(e.to_string()))?.into_owned();
            let name = full
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned();
            if name.is_empty() || name.starts_with('.') || full.starts_with("__MACOSX") {
                continue;
            }
            if out.len() >= UNZIP_MAX_FILES {
                return Err(bad(format!("more than {UNZIP_MAX_FILES} files")));
            }
            let tmp = into.join(format!(".foreman-unzip-{}", uuid::Uuid::new_v4()));
            let mut w = std::fs::File::create(&tmp).map_err(|e| bad(e.to_string()))?;
            out.push((name, tmp));
            let left = UNZIP_MAX_BYTES.saturating_sub(total);
            let n = std::io::copy(&mut std::io::Read::take(&mut entry, left + 1), &mut w)
                .map_err(|e| bad(e.to_string()))?;
            total += n;
            if total > UNZIP_MAX_BYTES {
                return Err(bad("it unpacks to more than 4 GiB".into()));
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (_, p) in &out {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    Ok(out)
}

/// Where an imported Library file came from (Library file Inspector → Source, W8).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct LibrarySource {
    #[ts(type = "number")]
    pub entry_id: i64,
    pub site: Site,
    pub remote_model_id: String,
    pub remote_variant_id: String,
    pub variant_title: Option<String>,
    pub model_url: String,
    pub title: String,
    pub designer: Option<String>,
    pub designer_url: Option<String>,
    pub licence_code: Option<String>,
    pub licence_url: Option<String>,
    pub licence: Option<licence::Licence>,
    pub remote_updated_at: Option<String>,
    pub imported_at: String,
}

/// What an import writes for one file.
#[derive(Debug, Clone)]
pub struct NewSource {
    pub site: Site,
    pub remote_model_id: String,
    pub remote_variant_id: String,
    pub variant_title: Option<String>,
    pub model_url: String,
    pub title: String,
    pub designer: Option<String>,
    pub designer_url: Option<String>,
    pub licence_code: Option<String>,
    pub licence_url: Option<String>,
    pub remote_updated_at: Option<String>,
}

impl NewSource {
    pub fn from_detail(d: &ModelDetail, variant_id: &str) -> Self {
        let variant_title = d
            .variants
            .iter()
            .find(|v| v.id() == variant_id)
            .map(|v| v.title().to_owned())
            .filter(|t| !t.is_empty());
        Self {
            site: d.card.site,
            remote_model_id: d.card.id.clone(),
            remote_variant_id: variant_id.to_owned(),
            variant_title,
            model_url: d.card.url.clone(),
            title: d.card.title.clone(),
            designer: Some(d.card.designer.name.clone()).filter(|n| !n.is_empty()),
            designer_url: d.card.designer.url.clone(),
            licence_code: d
                .licence
                .as_ref()
                .map(|l| l.code.clone())
                .or_else(|| d.card.licence.clone()),
            licence_url: d.licence.as_ref().and_then(|l| l.url.clone()),
            remote_updated_at: d.updated_at.clone(),
        }
    }
}

pub async fn record_source(
    pool: &SqlitePool,
    entry_id: i64,
    s: &NewSource,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT OR REPLACE INTO library_source (entry_id, site, remote_model_id, remote_variant_id, \
         variant_title, model_url, title, designer, designer_url, licence_code, licence_url, \
         remote_updated_at, imported_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(entry_id)
    .bind(s.site.as_str())
    .bind(&s.remote_model_id)
    .bind(&s.remote_variant_id)
    .bind(&s.variant_title)
    .bind(&s.model_url)
    .bind(&s.title)
    .bind(&s.designer)
    .bind(&s.designer_url)
    .bind(&s.licence_code)
    .bind(&s.licence_url)
    .bind(&s.remote_updated_at)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

fn source_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<LibrarySource, AppError> {
    let site: String = r.try_get("site").map_err(db)?;
    let licence_code: Option<String> = r.try_get("licence_code").map_err(db)?;
    Ok(LibrarySource {
        entry_id: r.try_get("entry_id").map_err(db)?,
        site: Site::parse(&site)?,
        remote_model_id: r.try_get("remote_model_id").map_err(db)?,
        remote_variant_id: r.try_get("remote_variant_id").map_err(db)?,
        variant_title: r.try_get("variant_title").map_err(db)?,
        model_url: r.try_get("model_url").map_err(db)?,
        title: r.try_get("title").map_err(db)?,
        designer: r.try_get("designer").map_err(db)?,
        designer_url: r.try_get("designer_url").map_err(db)?,
        licence: licence_code.as_deref().and_then(licence::lookup),
        licence_code,
        licence_url: r.try_get("licence_url").map_err(db)?,
        remote_updated_at: r.try_get("remote_updated_at").map_err(db)?,
        imported_at: r.try_get("imported_at").map_err(db)?,
    })
}

/// The source of a Library file, if it was imported.
pub async fn source_of(
    pool: &SqlitePool,
    entry_id: i64,
) -> Result<Option<LibrarySource>, AppError> {
    let row = sqlx::query("SELECT * FROM library_source WHERE entry_id = ?")
        .bind(entry_id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    row.as_ref().map(source_from_row).transpose()
}

/// Live (not trashed) Library files imported from this model: variant id → (entry id,
/// imported at). Dedupe and the "Imported 17 Dec" line use it.
pub async fn imported_variants(
    pool: &SqlitePool,
    site: Site,
    model_id: &str,
) -> Result<HashMap<String, (i64, String)>, AppError> {
    let rows = sqlx::query(
        "SELECT s.remote_variant_id, s.entry_id, s.imported_at FROM library_source s \
         JOIN library_entry e ON e.id = s.entry_id \
         WHERE s.site = ? AND s.remote_model_id = ? AND e.deleted_at IS NULL \
         ORDER BY s.imported_at",
    )
    .bind(site.as_str())
    .bind(model_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    let mut out = HashMap::new();
    for r in rows {
        out.insert(
            r.try_get("remote_variant_id").map_err(db)?,
            (
                r.try_get("entry_id").map_err(db)?,
                r.try_get("imported_at").map_err(db)?,
            ),
        );
    }
    Ok(out)
}

/// Which of these model ids have a live imported file ("In Library" badge).
pub async fn imported_models(
    pool: &SqlitePool,
    site: Site,
    ids: &[String],
) -> Result<HashSet<String>, AppError> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    // Ids come from a page of cards (tens at most); bound one by one.
    let marks = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT DISTINCT s.remote_model_id FROM library_source s \
         JOIN library_entry e ON e.id = s.entry_id \
         WHERE s.site = ? AND e.deleted_at IS NULL AND s.remote_model_id IN ({marks})"
    );
    let mut q = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql)).bind(site.as_str());
    for id in ids {
        q = q.bind(id);
    }
    Ok(q.fetch_all(pool).await.map_err(db)?.into_iter().collect())
}

// ---------------------------------------------------------------------------
// MakerWorld daily download limit (W12)
// ---------------------------------------------------------------------------

/// One account's MakerWorld downloads today (`GET /api/models-web/makerworld/usage`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct MakerworldUsage {
    #[ts(type = "number")]
    pub account_id: i64,
    pub label: String,
    /// The asking person's own account.
    pub own: bool,
    /// The MakerWorld default: what people without their own account download with.
    pub is_default: bool,
    /// Whose personal account this is, when it is someone else's (a personal default):
    /// downloads through it count against that person's daily limit.
    pub owner: Option<String>,
    /// Distinct models downloaded today (UTC).
    #[ts(type = "number")]
    pub today: i64,
    #[ts(type = "number | null")]
    pub limit: Option<i64>,
    /// Imports wait until then after a limit refusal (RFC 3339).
    pub blocked_until: Option<String>,
}

fn day_of(now: DateTime<Utc>) -> String {
    now.format("%Y-%m-%d").to_string()
}

/// The next UTC midnight: when the day turns (until MakerWorld shows its own reset).
pub fn next_day(now: DateTime<Utc>) -> DateTime<Utc> {
    (now.date_naive() + Duration::days(1))
        .and_time(NaiveTime::MIN)
        .and_utc()
}

/// Distinct designs this account downloaded on `now`'s UTC day.
pub async fn today_count(
    pool: &SqlitePool,
    account_id: i64,
    now: DateTime<Utc>,
) -> Result<i64, AppError> {
    sqlx::query_scalar(
        "SELECT COUNT(DISTINCT design_id) FROM makerworld_download WHERE account_id = ? AND day = ?",
    )
    .bind(account_id)
    .bind(day_of(now))
    .fetch_one(pool)
    .await
    .map_err(db)
}

async fn downloaded_today(
    pool: &SqlitePool,
    account_id: i64,
    design_id: &str,
    now: DateTime<Utc>,
) -> Result<bool, AppError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM makerworld_download WHERE account_id = ? AND day = ? AND design_id = ?",
    )
    .bind(account_id)
    .bind(day_of(now))
    .bind(design_id)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    Ok(n > 0)
}

/// Whether downloading `design_id` now would go over the account's limit, and until
/// when it must wait. `None` = go ahead. A design already downloaded today never waits
/// for the count (it counts once), only for an active block.
pub async fn must_wait(
    pool: &SqlitePool,
    account_id: i64,
    design_id: &str,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, AppError> {
    let row = sqlx::query(
        "SELECT makerworld_daily_limit, makerworld_blocked_until FROM bambu_account WHERE id = ?",
    )
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(db)?
    .ok_or_else(|| AppError::NotFound(format!("Bambu account {account_id}")))?;
    let limit: Option<i64> = row.try_get("makerworld_daily_limit").map_err(db)?;
    let blocked: Option<DateTime<Utc>> = row
        .try_get::<Option<String>, _>("makerworld_blocked_until")
        .map_err(db)?
        .and_then(|s| s.parse().ok());
    if let Some(b) = blocked.filter(|b| *b > now) {
        return Ok(Some(b));
    }
    if downloaded_today(pool, account_id, design_id, now).await? {
        return Ok(None);
    }
    match limit {
        Some(l) if today_count(pool, account_id, now).await? >= l => Ok(Some(next_day(now))),
        _ => Ok(None),
    }
}

/// Count a successful download, and forget days older than 30.
pub async fn record_download(
    pool: &SqlitePool,
    account_id: i64,
    design_id: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO makerworld_download (account_id, day, design_id, at) VALUES (?, ?, ?, ?)",
    )
    .bind(account_id)
    .bind(day_of(now))
    .bind(design_id)
    .bind(now.to_rfc3339())
    .execute(pool)
    .await
    .map_err(db)?;
    sqlx::query("DELETE FROM makerworld_download WHERE day < ?")
        .bind(day_of(now - Duration::days(KEEP_DAYS)))
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// MakerWorld refused a download for the limit: block the account until the day turns,
/// and fill the limit with today's count if it was empty. Returns (count today, whether
/// the limit was filled now, blocked until).
pub async fn limit_refused(
    pool: &SqlitePool,
    account_id: i64,
    now: DateTime<Utc>,
) -> Result<(i64, bool, DateTime<Utc>), AppError> {
    let today = today_count(pool, account_id, now).await?;
    let until = next_day(now);
    let filled = sqlx::query(
        "UPDATE bambu_account SET makerworld_daily_limit = ? \
         WHERE id = ? AND makerworld_daily_limit IS NULL AND ? > 0",
    )
    .bind(today)
    .bind(account_id)
    .bind(today)
    .execute(pool)
    .await
    .map_err(db)?
    .rows_affected()
        > 0;
    sqlx::query("UPDATE bambu_account SET makerworld_blocked_until = ? WHERE id = ?")
        .bind(until.to_rfc3339())
        .bind(account_id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok((today, filled, until))
}

/// Every account's MakerWorld downloads today.
/// MakerWorld use of the accounts `user_id` can download with: their own, and the shared
/// ones when `with_shared`. Other people's accounts are never listed.
/// Daily counts for the accounts a person may see: their own, the MakerWorld default
/// (`default_id`), and every shared account when `all_shared` (they manage them). Other
/// people's accounts never show, except a personal default, named by its owner.
pub async fn usage(
    pool: &SqlitePool,
    now: DateTime<Utc>,
    user_id: Option<i64>,
    default_id: Option<i64>,
    all_shared: bool,
) -> Result<Vec<MakerworldUsage>, AppError> {
    let rows = sqlx::query(
        "SELECT a.id, a.label, a.makerworld_daily_limit, a.makerworld_blocked_until, \
         (?2 IS NOT NULL AND a.user_id IS ?2) AS own, (a.id IS ?3) AS is_default, \
         CASE WHEN a.user_id IS NOT NULL AND a.user_id IS NOT ?2 \
              THEN COALESCE(NULLIF(u.display_name, ''), u.username) END AS owner, \
         (SELECT COUNT(DISTINCT d.design_id) FROM makerworld_download d \
          WHERE d.account_id = a.id AND d.day = ?1) AS today \
         FROM bambu_account a LEFT JOIN user u ON u.id = a.user_id \
         WHERE (?2 IS NOT NULL AND a.user_id = ?2) OR a.id IS ?3 \
            OR (?4 AND a.user_id IS NULL) \
         ORDER BY own DESC, is_default DESC, a.id",
    )
    .bind(day_of(now))
    .bind(user_id)
    .bind(default_id)
    .bind(all_shared)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let blocked: Option<String> = r.try_get("makerworld_blocked_until").map_err(db)?;
            Ok(MakerworldUsage {
                account_id: r.try_get("id").map_err(db)?,
                label: r.try_get("label").map_err(db)?,
                own: r.try_get::<i64, _>("own").map_err(db)? != 0,
                is_default: r.try_get::<i64, _>("is_default").map_err(db)? != 0,
                owner: r.try_get("owner").map_err(db)?,
                today: r.try_get("today").map_err(db)?,
                limit: r.try_get("makerworld_daily_limit").map_err(db)?,
                blocked_until: blocked
                    .filter(|b| b.parse::<DateTime<Utc>>().is_ok_and(|t| t > now)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bambu_cloud::Region, db::ForemanDb, repo::bambu_account};

    async fn pool() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        (dir, db.pool)
    }

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().expect("time")
    }

    #[test]
    fn folders_are_safe() {
        assert_eq!(
            folder_for(Site::Makerworld, "Cable clips (A1, A1 mini without AMS)"),
            "Models/MakerWorld/Cable clips (A1, A1 mini without AMS)"
        );
        assert_eq!(
            folder_for(Site::Printables, "a/b:c?  d"),
            "Models/Printables/a b c d"
        );
        assert_eq!(
            folder_for(Site::Printables, "../.."),
            "Models/Printables/Untitled"
        );
        assert_eq!(
            folder_for(Site::Printables, "  "),
            "Models/Printables/Untitled"
        );
        assert_eq!(
            folder_for(Site::Printables, &"x".repeat(300)).len(),
            "Models/Printables/".len() + 80
        );
        assert!(
            crate::library::store::clean_rel(&folder_for(Site::Makerworld, ".foreman-x")).is_ok()
        );
        assert_eq!(file_name_for("../../etc/passwd", "f.3mf"), "passwd");
        assert_eq!(file_name_for("", "f.3mf"), "f.3mf");
        assert_eq!(file_name_for("a:b.3mf", "f"), "a_b.3mf");
    }

    #[tokio::test]
    async fn the_limit_counts_designs_per_day() {
        let (_d, pool) = pool().await;
        let a = bambu_account::create(&pool, "A", Region::Global, "a@example.com")
            .await
            .expect("a");
        let now = at("2026-12-17T20:00:00Z");
        // No limit known: never waits.
        assert_eq!(must_wait(&pool, a.id, "1", now).await.expect("w"), None);
        record_download(&pool, a.id, "1", now).await.expect("1");
        record_download(&pool, a.id, "1", now)
            .await
            .expect("1 again, other profile");
        record_download(&pool, a.id, "2", now).await.expect("2");
        assert_eq!(today_count(&pool, a.id, now).await.expect("n"), 2);

        bambu_account::set_makerworld_limit(&pool, a.id, Some(2))
            .await
            .expect("limit");
        assert_eq!(
            must_wait(&pool, a.id, "3", now).await.expect("w"),
            Some(at("2026-12-18T00:00:00Z"))
        );
        // A model already downloaded today counts once: another profile may go.
        assert_eq!(must_wait(&pool, a.id, "1", now).await.expect("w"), None);
        // The next day starts at zero.
        assert_eq!(
            must_wait(&pool, a.id, "3", at("2026-12-18T00:00:01Z"))
                .await
                .expect("w"),
            None
        );
    }

    #[tokio::test]
    async fn a_refusal_fills_an_empty_limit_and_blocks_until_midnight() {
        let (_d, pool) = pool().await;
        let a = bambu_account::create(&pool, "A", Region::Global, "a@example.com")
            .await
            .expect("a");
        let now = at("2026-12-17T20:00:00Z");
        for d in ["1", "2", "3"] {
            record_download(&pool, a.id, d, now).await.expect("dl");
        }
        let (today, filled, until) = limit_refused(&pool, a.id, now).await.expect("refused");
        assert_eq!((today, filled), (3, true));
        assert_eq!(until, at("2026-12-18T00:00:00Z"));
        // Even a model downloaded today waits for the block.
        assert_eq!(
            must_wait(&pool, a.id, "1", now).await.expect("w"),
            Some(until)
        );
        let u = usage(&pool, now, None, None, true).await.expect("usage");
        assert_eq!((u[0].today, u[0].limit), (3, Some(3)));
        assert!(!u[0].own && !u[0].is_default && u[0].owner.is_none());
        assert!(usage(&pool, now, Some(1), None, false)
            .await
            .expect("own only")
            .is_empty());
        let d = usage(&pool, now, Some(1), Some(a.id), false)
            .await
            .expect("the default shows");
        assert!(d.len() == 1 && d[0].is_default);
        assert!(u[0].blocked_until.is_some());
        // A second refusal keeps the observed limit.
        record_download(&pool, a.id, "4", now).await.expect("dl");
        let (_, filled, _) = limit_refused(&pool, a.id, now).await.expect("again");
        assert!(!filled);
        let later = at("2026-12-18T00:00:01Z");
        assert_eq!(
            usage(&pool, later, None, None, true).await.expect("u")[0].blocked_until,
            None
        );
    }

    #[tokio::test]
    async fn old_days_are_forgotten() {
        let (_d, pool) = pool().await;
        let a = bambu_account::create(&pool, "A", Region::Global, "a@example.com")
            .await
            .expect("a");
        record_download(&pool, a.id, "1", at("2026-10-01T10:00:00Z"))
            .await
            .expect("old");
        record_download(&pool, a.id, "2", at("2026-12-17T10:00:00Z"))
            .await
            .expect("new");
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM makerworld_download")
            .fetch_one(&pool)
            .await
            .expect("n");
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn sources_follow_live_entries() {
        let (dir, pool) = pool().await;
        let store = crate::library::LibraryStore::new(dir.path(), pool.clone()).expect("store");
        let tmp = store.tmp_dir().join("x.stl");
        std::fs::write(&tmp, b"solid x\nendsolid x\n").expect("write");
        let e = store
            .add_file(&folder_for(Site::Printables, "Klamma"), "x.stl", &tmp)
            .await
            .expect("add");
        let src = NewSource {
            site: Site::Printables,
            remote_model_id: "359285".into(),
            remote_variant_id: "stl:1".into(),
            variant_title: Some("x.stl".into()),
            model_url: "https://www.printables.com/model/359285".into(),
            title: "Klamma".into(),
            designer: Some("FH".into()),
            designer_url: None,
            licence_code: Some("CC-BY-SA".into()),
            licence_url: None,
            remote_updated_at: None,
        };
        record_source(&pool, e.id, &src).await.expect("source");
        let s = source_of(&pool, e.id).await.expect("q").expect("some");
        assert_eq!(s.licence.map(|l| l.code), Some("CC-BY-SA".into()));
        let ids = vec!["359285".to_owned(), "1".to_owned()];
        assert_eq!(
            imported_models(&pool, Site::Printables, &ids)
                .await
                .expect("q")
                .len(),
            1
        );
        assert!(imported_variants(&pool, Site::Printables, "359285")
            .await
            .expect("q")
            .contains_key("stl:1"));
        store.trash(e.id).await.expect("trash");
        assert!(imported_models(&pool, Site::Printables, &ids)
            .await
            .expect("q")
            .is_empty());
    }
}
