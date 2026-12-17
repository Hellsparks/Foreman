//! Repository for the `bambu_account` table (doc 07 §B).
//!
//! Many accounts by design: every function takes an account id, and every write touches
//! only that row. The token column holds a value sealed with `SecretBox`; it is only
//! read by [`get_sealed_token`] and never part of [`BambuAccount`].

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::{bambu_cloud::Region, error::AppError};

/// An account as the API shows it. Never carries the token.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct BambuAccount {
    #[ts(type = "number")]
    pub id: i64,
    pub label: String,
    pub region: Region,
    pub email: String,
    /// A token is stored (it may still be expired or rejected).
    pub has_token: bool,
    pub token_expires_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Bambu refused the stored token: the cloud connection stopped until a new one is stored.
    pub token_rejected_at: Option<DateTime<Utc>>,
    /// Printers that reference this account.
    #[ts(type = "number")]
    pub printer_count: i64,
    pub created_at: DateTime<Utc>,
    /// "Use for MakerWorld downloads" (doc 24 W6); one account at most.
    pub makerworld_use: bool,
    /// MakerWorld's daily download limit as last observed (doc 24 W12), or as set.
    #[ts(type = "number | null")]
    pub makerworld_daily_limit: Option<i64>,
    /// The person whose own account this is (My account), or `None` for a shared one
    /// (Settings → Integrations). Only shared accounts serve printers.
    #[ts(type = "number | null")]
    pub user_id: Option<i64>,
}

#[derive(FromRow)]
struct Row {
    id: i64,
    label: String,
    region: String,
    email: String,
    has_token: i64,
    token_expires_at: Option<String>,
    last_ok_at: Option<String>,
    last_error: Option<String>,
    token_rejected_at: Option<String>,
    printer_count: i64,
    created_at: String,
    makerworld_use: i64,
    makerworld_daily_limit: Option<i64>,
    user_id: Option<i64>,
}

fn dt(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|s| s.parse().ok())
}

impl Row {
    fn into_domain(self) -> Result<BambuAccount, AppError> {
        Ok(BambuAccount {
            id: self.id,
            label: self.label,
            region: Region::parse(&self.region)
                .map_err(|e| AppError::Database(format!("bambu_account.region: {e}")))?,
            email: self.email,
            has_token: self.has_token != 0,
            token_expires_at: dt(self.token_expires_at),
            last_ok_at: dt(self.last_ok_at),
            last_error: self.last_error,
            token_rejected_at: dt(self.token_rejected_at),
            printer_count: self.printer_count,
            created_at: dt(Some(self.created_at)).unwrap_or_else(Utc::now),
            makerworld_use: self.makerworld_use != 0,
            makerworld_daily_limit: self.makerworld_daily_limit,
            user_id: self.user_id,
        })
    }
}

const SELECT: &str =
    "SELECT a.id, a.label, a.region, a.email, (a.token IS NOT NULL) AS has_token, \
     a.token_expires_at, a.last_ok_at, a.last_error, a.token_rejected_at, \
     (SELECT COUNT(*) FROM printer p WHERE p.bambu_account_id = a.id) AS printer_count, \
     a.created_at, a.makerworld_use, a.makerworld_daily_limit, a.user_id FROM bambu_account a";

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// Every account, shared and personal (internal use; the API lists by owner).
pub async fn list(pool: &SqlitePool) -> Result<Vec<BambuAccount>, AppError> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} ORDER BY a.id")))
        .fetch_all(pool)
        .await
        .map_err(db)?;
    rows.into_iter().map(Row::into_domain).collect()
}

/// The shared accounts (`owner` `None`) or one person's own accounts.
pub async fn list_owned(
    pool: &SqlitePool,
    owner: Option<i64>,
) -> Result<Vec<BambuAccount>, AppError> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE a.user_id IS ? ORDER BY a.id"
    )))
    .bind(owner)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    rows.into_iter().map(Row::into_domain).collect()
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<BambuAccount, AppError> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = ?")))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    row.ok_or_else(|| AppError::NotFound(format!("Bambu account {id}")))?
        .into_domain()
}

/// A new shared account (signed out).
pub async fn create(
    pool: &SqlitePool,
    label: &str,
    region: Region,
    email: &str,
) -> Result<BambuAccount, AppError> {
    create_owned(pool, None, label, region, email).await
}

/// A new account, shared (`owner` `None`) or that person's own (signed out).
pub async fn create_owned(
    pool: &SqlitePool,
    owner: Option<i64>,
    label: &str,
    region: Region,
    email: &str,
) -> Result<BambuAccount, AppError> {
    let label = label.trim();
    let email = email.trim();
    if email.is_empty() {
        return Err(AppError::InvalidInput("email is required".into()));
    }
    let label = if label.is_empty() { email } else { label };
    let now = Utc::now().to_rfc3339();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO bambu_account (label, region, email, created_at, updated_at, user_id) \
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(label)
    .bind(region.as_str())
    .bind(email)
    .bind(&now)
    .bind(&now)
    .bind(owner)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    get(pool, id).await
}

/// Delete an account; printers that referenced it fall back to `NULL` (FK `SET NULL`).
pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let done = sqlx::query("DELETE FROM bambu_account WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("Bambu account {id}")));
    }
    Ok(())
}

/// The sealed token (decrypt with `SecretBox::open`), if any.
pub async fn get_sealed_token(pool: &SqlitePool, id: i64) -> Result<Option<String>, AppError> {
    Ok(
        sqlx::query_scalar::<_, Option<String>>("SELECT token FROM bambu_account WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await
            .map_err(db)?
            .flatten(),
    )
}

/// Store a freshly issued token (already sealed); marks the account healthy.
pub async fn set_token(
    pool: &SqlitePool,
    id: i64,
    sealed_token: &str,
    expires_at: Option<DateTime<Utc>>,
) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE bambu_account SET token = ?, token_expires_at = ?, last_ok_at = ?, \
         last_error = NULL, token_rejected_at = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(sealed_token)
    .bind(expires_at.map(|d| d.to_rfc3339()))
    .bind(&now)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// A Bambu call on this account worked.
pub async fn mark_ok(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE bambu_account SET last_ok_at = ?, last_error = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(&now)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// Bambu refused this account's token (MQTT `BadUserNamePassword` / REST 401). The
/// cloud connection stops until [`set_token`] stores a new one. Touches only this row.
pub async fn mark_token_rejected(pool: &SqlitePool, id: i64, error: &str) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE bambu_account SET token_rejected_at = COALESCE(token_rejected_at, ?), \
         last_error = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&now)
    .bind(error)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// A Bambu call or sign-in on this account failed. Touches only this row.
pub async fn mark_error(pool: &SqlitePool, id: i64, error: &str) -> Result<(), AppError> {
    sqlx::query("UPDATE bambu_account SET last_error = ?, updated_at = ? WHERE id = ?")
        .bind(error)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// Make `id` the account MakerWorld downloads use (`on`), or stop using it. Turning one
/// on turns the others of the same owner off (the shared ones, or that person's own).
pub async fn set_makerworld_use(pool: &SqlitePool, id: i64, on: bool) -> Result<(), AppError> {
    let a = get(pool, id).await?;
    let mut tx = pool.begin().await.map_err(db)?;
    if on {
        sqlx::query("UPDATE bambu_account SET makerworld_use = 0 WHERE id != ? AND user_id IS ?")
            .bind(id)
            .bind(a.user_id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    sqlx::query("UPDATE bambu_account SET makerworld_use = ?, updated_at = ? WHERE id = ?")
        .bind(i64::from(on))
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)
}

/// Set (or clear) the account's MakerWorld daily limit by hand.
pub async fn set_makerworld_limit(
    pool: &SqlitePool,
    id: i64,
    limit: Option<i64>,
) -> Result<(), AppError> {
    if limit.is_some_and(|l| l < 1) {
        return Err(AppError::InvalidInput(
            "the daily limit must be at least 1".into(),
        ));
    }
    let done = sqlx::query("UPDATE bambu_account SET makerworld_daily_limit = ? WHERE id = ?")
        .bind(limit)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("Bambu account {id}")));
    }
    Ok(())
}

/// The shared account MakerWorld downloads use: the one marked, else the first shared
/// account with a token that Bambu has not rejected.
pub async fn makerworld_account(pool: &SqlitePool) -> Result<Option<i64>, AppError> {
    own_makerworld_account(pool, None).await
}

/// Among the accounts of `owner` (`None` = shared): the one marked for MakerWorld, else
/// the first with a token Bambu has not rejected.
pub async fn own_makerworld_account(
    pool: &SqlitePool,
    owner: Option<i64>,
) -> Result<Option<i64>, AppError> {
    sqlx::query_scalar(
        "SELECT id FROM bambu_account WHERE user_id IS ? AND token IS NOT NULL \
         AND token_rejected_at IS NULL ORDER BY makerworld_use DESC, id LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(pool)
    .await
    .map_err(db)
}

/// Whether a person's own account exists at all (signed in or not).
pub async fn has_own_account(pool: &SqlitePool, user_id: i64) -> Result<bool, AppError> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bambu_account WHERE user_id = ?")
        .bind(user_id)
        .fetch_one(pool)
        .await
        .map_err(db)?;
    Ok(n > 0)
}

/// Setting key (doc 24 W6a): the account id that people without their own Bambu account
/// import from MakerWorld with. Unset = none: they are asked to sign in. Migration 0038
/// replaced the earlier "shared fallback" switch with it.
pub const DEFAULT_KEY: &str = "models_web.makerworld_default";

/// The MakerWorld default account, if one is designated and still exists.
pub async fn makerworld_default(pool: &SqlitePool) -> Result<Option<BambuAccount>, AppError> {
    let Some(id) = crate::repo::setting::get(pool, DEFAULT_KEY)
        .await?
        .and_then(|v| v.parse::<i64>().ok())
    else {
        return Ok(None);
    };
    match get(pool, id).await {
        Ok(a) => Ok(Some(a)),
        Err(AppError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Designate (`Some`) or clear (`None`) the MakerWorld default. A shared account can be
/// designated by whoever may change system settings (the caller checks that); a personal
/// account only by its owner (`by`), as their own opt-in, because downloads through it
/// count against their MakerWorld daily limit. The shared accounts' "Use for MakerWorld"
/// flag mirrors the choice, so the Bambu Cloud list shows it.
pub async fn set_makerworld_default(
    pool: &SqlitePool,
    id: Option<i64>,
    by: Option<i64>,
) -> Result<(), AppError> {
    if let Some(id) = id {
        let a = get(pool, id).await?;
        if a.user_id.is_some() && a.user_id != by {
            return Err(AppError::Forbidden(
                "only its owner can make a personal Bambu account the MakerWorld default".into(),
            ));
        }
    }
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await.map_err(db)?;
    match id {
        Some(id) => {
            sqlx::query("INSERT OR REPLACE INTO setting (key, value, updated_at) VALUES (?, ?, ?)")
                .bind(DEFAULT_KEY)
                .bind(id.to_string())
                .bind(&now)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        None => {
            sqlx::query("DELETE FROM setting WHERE key = ?")
                .bind(DEFAULT_KEY)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
    }
    sqlx::query(
        "UPDATE bambu_account SET makerworld_use = (id IS ?), updated_at = ? \
         WHERE user_id IS NULL AND makerworld_use <> (id IS ?)",
    )
    .bind(id)
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)
}

/// A token is stored and Bambu has not refused it.
fn signed_in(a: &BambuAccount) -> bool {
    a.has_token && a.token_rejected_at.is_none()
}

/// Which account a person's MakerWorld download uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MakerworldPick {
    /// Their own account.
    Own(i64),
    /// The MakerWorld default (they have no own account).
    Default(i64),
    /// They have an own account, but it isn't signed in (or Bambu refused it).
    OwnSignedOut,
    /// The default account isn't signed in (or Bambu refused it).
    DefaultSignedOut,
    /// No own account and no default.
    None,
}

/// A person's own signed-in account first; with none of their own, the MakerWorld
/// default. An own account that is signed out does not fall back: the person signs it in
/// again. `user_id` `None` (desktop app before people are set up) also takes the first
/// signed-in shared account when no default is designated.
pub async fn makerworld_account_for(
    pool: &SqlitePool,
    user_id: Option<i64>,
) -> Result<MakerworldPick, AppError> {
    if let Some(uid) = user_id {
        if let Some(id) = own_makerworld_account(pool, Some(uid)).await? {
            return Ok(MakerworldPick::Own(id));
        }
        if has_own_account(pool, uid).await? {
            return Ok(MakerworldPick::OwnSignedOut);
        }
    }
    if let Some(a) = makerworld_default(pool).await? {
        return Ok(if signed_in(&a) {
            MakerworldPick::Default(a.id)
        } else {
            MakerworldPick::DefaultSignedOut
        });
    }
    if user_id.is_none() {
        if let Some(id) = makerworld_account(pool).await? {
            return Ok(MakerworldPick::Default(id));
        }
    }
    Ok(MakerworldPick::None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ForemanDb;

    #[tokio::test]
    async fn one_makerworld_account_at_most() {
        let (_d, pool) = pool().await;
        let a = create(&pool, "A", Region::Global, "a@example.com")
            .await
            .expect("a");
        let b = create(&pool, "B", Region::Global, "b@example.com")
            .await
            .expect("b");
        assert_eq!(makerworld_account(&pool).await.expect("none"), None);
        set_token(&pool, a.id, "enc:v1:a", None).await.expect("ta");
        set_token(&pool, b.id, "enc:v1:b", None).await.expect("tb");
        assert_eq!(makerworld_account(&pool).await.expect("first"), Some(a.id));
        set_makerworld_use(&pool, b.id, true).await.expect("b on");
        assert_eq!(makerworld_account(&pool).await.expect("b"), Some(b.id));
        set_makerworld_use(&pool, a.id, true).await.expect("a on");
        assert!(!get(&pool, b.id).await.expect("b").makerworld_use);
        assert!(get(&pool, a.id).await.expect("a").makerworld_use);
        mark_token_rejected(&pool, a.id, "401")
            .await
            .expect("rejected");
        assert_eq!(
            makerworld_account(&pool).await.expect("fallback"),
            Some(b.id)
        );
        set_makerworld_limit(&pool, b.id, Some(40))
            .await
            .expect("limit");
        assert_eq!(
            get(&pool, b.id).await.expect("b").makerworld_daily_limit,
            Some(40)
        );
        assert!(set_makerworld_limit(&pool, b.id, Some(0)).await.is_err());
        assert!(set_makerworld_use(&pool, 999, true).await.is_err());
    }

    async fn person(pool: &SqlitePool, name: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO user (username, password_hash, role, created_at) \
             VALUES (?, 'x', 'operator', '2026-12-17T00:00:00Z') RETURNING id",
        )
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("user")
    }

    #[tokio::test]
    async fn own_account_first_then_the_default() {
        let (_d, pool) = pool().await;
        let ann = person(&pool, "ann").await;
        let bob = person(&pool, "bob").await;
        let shared = create(&pool, "Shop", Region::Global, "shop@example.com")
            .await
            .expect("shared");
        set_token(&pool, shared.id, "enc:v1:s", None)
            .await
            .expect("ts");
        let own = create_owned(&pool, Some(ann), "Ann", Region::Global, "ann@example.com")
            .await
            .expect("own");
        assert_eq!(own.user_id, Some(ann));

        // Ann's account is signed out: she is asked to sign it in, not given the shared one.
        assert_eq!(
            makerworld_account_for(&pool, Some(ann)).await.expect("p"),
            MakerworldPick::OwnSignedOut
        );
        set_token(&pool, own.id, "enc:v1:a", None)
            .await
            .expect("ta");
        assert_eq!(
            makerworld_account_for(&pool, Some(ann)).await.expect("p"),
            MakerworldPick::Own(own.id)
        );
        // Bob has none and no default is designated: he is asked to sign in.
        assert_eq!(
            makerworld_account_for(&pool, Some(bob)).await.expect("p"),
            MakerworldPick::None
        );
        // The desktop app before people exist still finds the shared account.
        assert_eq!(
            makerworld_account_for(&pool, None).await.expect("p"),
            MakerworldPick::Default(shared.id)
        );
        // A shared default: Bob imports through it; the shared flag mirrors it.
        set_makerworld_default(&pool, Some(shared.id), Some(bob))
            .await
            .expect("shared default");
        assert_eq!(
            makerworld_account_for(&pool, Some(bob)).await.expect("p"),
            MakerworldPick::Default(shared.id)
        );
        assert!(get(&pool, shared.id).await.expect("s").makerworld_use);
        // Ann's personal account: only Ann can offer it.
        assert!(matches!(
            set_makerworld_default(&pool, Some(own.id), Some(bob)).await,
            Err(AppError::Forbidden(_))
        ));
        set_makerworld_default(&pool, Some(own.id), Some(ann))
            .await
            .expect("ann's default");
        assert_eq!(
            makerworld_account_for(&pool, Some(bob)).await.expect("p"),
            MakerworldPick::Default(own.id)
        );
        assert!(!get(&pool, shared.id).await.expect("s").makerworld_use);
        // A default Bambu refused: asked to sign in, no silent switch to another account.
        mark_token_rejected(&pool, own.id, "401")
            .await
            .expect("rejected");
        assert_eq!(
            makerworld_account_for(&pool, Some(bob)).await.expect("p"),
            MakerworldPick::DefaultSignedOut
        );
        set_token(&pool, own.id, "enc:v1:a2", None)
            .await
            .expect("ta2");
        set_makerworld_default(&pool, None, Some(ann))
            .await
            .expect("cleared");
        assert!(makerworld_default(&pool).await.expect("d").is_none());
        assert_eq!(
            makerworld_account_for(&pool, Some(bob)).await.expect("p"),
            MakerworldPick::None
        );
        // Personal accounts never serve as the shared one, and marking stays per owner.
        assert_eq!(makerworld_account(&pool).await.expect("s"), Some(shared.id));
        set_makerworld_use(&pool, own.id, true)
            .await
            .expect("ann on");
        set_makerworld_use(&pool, shared.id, true)
            .await
            .expect("shared on");
        assert!(get(&pool, own.id).await.expect("own").makerworld_use);
        assert_eq!(list_owned(&pool, None).await.expect("shared").len(), 1);
        assert_eq!(list_owned(&pool, Some(ann)).await.expect("ann").len(), 1);
        assert!(list_owned(&pool, Some(bob)).await.expect("bob").is_empty());
        // Removing the person removes their account.
        sqlx::query("DELETE FROM user WHERE id = ?")
            .bind(ann)
            .execute(&pool)
            .await
            .expect("delete ann");
        assert!(matches!(
            get(&pool, own.id).await,
            Err(AppError::NotFound(_))
        ));
    }

    async fn pool() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        (dir, db.pool)
    }

    #[tokio::test]
    async fn accounts_are_independent() {
        let (_d, pool) = pool().await;
        let a = create(&pool, "Home", Region::Global, "a@example.com")
            .await
            .expect("a");
        let b = create(&pool, "", Region::China, "b@example.com")
            .await
            .expect("b");
        assert_eq!(b.label, "b@example.com");

        set_token(&pool, a.id, "enc:v1:aaa", None)
            .await
            .expect("tok");
        mark_error(&pool, b.id, "Incorrect password")
            .await
            .expect("err");

        let a2 = get(&pool, a.id).await.expect("a2");
        let b2 = get(&pool, b.id).await.expect("b2");
        assert!(a2.has_token && a2.last_error.is_none() && a2.last_ok_at.is_some());
        assert!(!b2.has_token);
        assert_eq!(b2.last_error.as_deref(), Some("Incorrect password"));
        assert_eq!(
            get_sealed_token(&pool, a.id).await.expect("t").as_deref(),
            Some("enc:v1:aaa")
        );
        assert_eq!(get_sealed_token(&pool, b.id).await.expect("t"), None);
        assert_eq!(list(&pool).await.expect("list").len(), 2);
    }

    #[tokio::test]
    async fn delete_unlinks_printers() {
        let (_d, pool) = pool().await;
        let a = create(&pool, "Home", Region::Global, "a@example.com")
            .await
            .expect("a");
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO printer (name, firmware, created_at, updated_at, bambu_account_id) \
             VALUES ('A1', 'bambu', ?, ?, ?)",
        )
        .bind(&now)
        .bind(&now)
        .bind(a.id)
        .execute(&pool)
        .await
        .expect("printer");
        assert_eq!(get(&pool, a.id).await.expect("a").printer_count, 1);
        delete(&pool, a.id).await.expect("delete");
        let linked: Option<i64> = sqlx::query_scalar("SELECT bambu_account_id FROM printer")
            .fetch_one(&pool)
            .await
            .expect("q");
        assert_eq!(linked, None);
        assert!(matches!(get(&pool, a.id).await, Err(AppError::NotFound(_))));
    }
}
