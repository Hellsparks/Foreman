//! Single-admin authentication primitives: Argon2id password hashing, random tokens
//! (stored as SHA-256 hashes), setup codes, and the DB access for admin / sessions /
//! API keys.

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Argon2,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use chrono::Utc;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

use crate::{domain::ApiKey, error::AppError, permissions::Role, users};

pub const MIN_PASSWORD_LEN: usize = 10;
pub const SESSION_TOKEN_PREFIX: &str = "fms_";
pub const API_KEY_PREFIX: &str = "fmk_";

fn db_err(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

// ---------------------------------------------------------------------------
// Passwords
// ---------------------------------------------------------------------------

pub fn check_password_rules(password: &str) -> Result<(), AppError> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(AppError::InvalidInput(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    Ok(())
}

/// Argon2id (default params) PHC string.
pub fn hash_password(password: &str) -> Result<String, AppError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("hash password: {e}")))
}

pub fn verify_password(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc)
        .map(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Tokens + setup codes
// ---------------------------------------------------------------------------

/// `prefix` + 32 random bytes (base64url).
pub fn random_token(prefix: &str) -> Result<String, AppError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| AppError::Internal(format!("getrandom: {e}")))?;
    Ok(format!("{prefix}{}", B64URL.encode(bytes)))
}

/// Tokens are high-entropy, so a fast hash is enough for at-rest storage.
pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// 8 characters as `XXXX-XXXX` from an unambiguous 32-letter alphabet (no 0/O/1/I).
pub fn generate_setup_code() -> Result<String, AppError> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| AppError::Internal(format!("getrandom: {e}")))?;
    let chars: String = bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % 32] as char)
        .collect();
    Ok(format!("{}-{}", &chars[..4], &chars[4..]))
}

/// Constant-time equality for secrets of equal length.
pub fn secure_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

// ---------------------------------------------------------------------------
// Owner (the first account; `admin_user` before doc 22)
// ---------------------------------------------------------------------------

/// True once the server has its owner (setup done).
pub async fn has_admin(pool: &SqlitePool) -> Result<bool, AppError> {
    Ok(users::owner(pool).await?.is_some())
}

/// `(username, password_hash)` of the owner, if one exists.
pub async fn get_admin(pool: &SqlitePool) -> Result<Option<(String, String)>, AppError> {
    sqlx::query_as("SELECT username, password_hash FROM user WHERE role = 'owner'")
        .fetch_optional(pool)
        .await
        .map_err(db_err)
}

pub async fn admin_username(pool: &SqlitePool) -> Result<Option<String>, AppError> {
    Ok(get_admin(pool).await?.map(|(u, _)| u))
}

/// Keep the old single-admin row in step with the owner, so a downgrade to a build
/// from before doc 22 still signs in (kept for one release).
async fn mirror_admin_user(
    conn: &mut SqliteConnection,
    username: &str,
    hash: &str,
) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO admin_user (id, username, password_hash, created_at, updated_at) \
         VALUES (1, ?, ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET username = excluded.username, \
           password_hash = excluded.password_hash, updated_at = excluded.updated_at",
    )
    .bind(username)
    .bind(hash)
    .bind(&now)
    .bind(&now)
    .execute(conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Create the owner. Fails if one already exists.
pub async fn create_admin(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<(), AppError> {
    let username = users::check_username(username)?;
    check_password_rules(password)?;
    let hash = hash_password(password)?;
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await.map_err(db_err)?;
    let res = sqlx::query(
        "INSERT INTO user (username, display_name, password_hash, role, created_at) \
         SELECT ?, ?, ?, 'owner', ? WHERE NOT EXISTS (SELECT 1 FROM user WHERE role = 'owner')",
    )
    .bind(&username)
    .bind(&username)
    .bind(&hash)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if res.rows_affected() == 0 {
        return Err(AppError::InvalidInput(
            "an admin account already exists".into(),
        ));
    }
    mirror_admin_user(&mut tx, &username, &hash).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Create or replace the owner (CLI `reset-admin`): new username and password, enabled
/// again, and only the owner's own sessions signed out. Other people are untouched.
pub async fn reset_admin(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<(), AppError> {
    let username = users::check_username(username)?;
    check_password_rules(password)?;
    let hash = hash_password(password)?;
    let Some(owner) = users::owner(pool).await? else {
        return create_admin(pool, &username, password).await;
    };
    let mut tx = pool.begin().await.map_err(db_err)?;
    sqlx::query(
        "UPDATE user SET username = ?, password_hash = ?, disabled_at = NULL, \
           expires_at = NULL, must_change_password = 0 WHERE id = ?",
    )
    .bind(&username)
    .bind(&hash)
    .bind(owner.id)
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            AppError::InvalidInput(format!("someone else already uses the username {username}"))
        }
        e => db_err(e),
    })?;
    // Sessions from before doc 22 have no user and count as the owner's.
    sqlx::query("DELETE FROM auth_session WHERE user_id = ? OR user_id IS NULL")
        .bind(owner.id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    mirror_admin_user(&mut tx, &username, &hash).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Result of a sign-in attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Login {
    Ok(users::User),
    /// Unknown username or wrong password (not told apart).
    Bad,
    /// Right password, but the account is disabled or its access ended.
    Inactive,
}

/// Check username (case-insensitive) + password.
pub async fn login(pool: &SqlitePool, username: &str, password: &str) -> Result<Login, AppError> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM user WHERE username = ?")
            .bind(username.trim())
            .fetch_optional(pool)
            .await
            .map_err(db_err)?;
    let Some((id, hash)) = row else {
        return Ok(Login::Bad);
    };
    if !verify_password(password, &hash) {
        return Ok(Login::Bad);
    }
    match users::get(pool, id).await? {
        Some(u) if u.is_active(Utc::now()) => Ok(Login::Ok(u)),
        Some(_) => Ok(Login::Inactive),
        None => Ok(Login::Bad),
    }
}

/// Check username + password; true only for an active account.
pub async fn check_login(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<bool, AppError> {
    Ok(matches!(
        login(pool, username, password).await?,
        Login::Ok(_)
    ))
}

// ---------------------------------------------------------------------------
// Sessions (expires_at = unix seconds)
// ---------------------------------------------------------------------------

/// Create a session with no user: the desktop app's in-process session and
/// `dev-token`. Such a session acts as the owner.
pub async fn create_session(
    pool: &SqlitePool,
    ttl_secs: i64,
    ip: Option<&str>,
    user_agent: Option<&str>,
) -> Result<(String, i64), AppError> {
    create_user_session(pool, None, ttl_secs, ip, user_agent).await
}

/// Create a session for `user_id`; returns the plaintext token (only ever shown to
/// the client).
pub async fn create_user_session(
    pool: &SqlitePool,
    user_id: Option<i64>,
    ttl_secs: i64,
    ip: Option<&str>,
    user_agent: Option<&str>,
) -> Result<(String, i64), AppError> {
    let token = random_token(SESSION_TOKEN_PREFIX)?;
    let expires_at = Utc::now().timestamp() + ttl_secs;
    sqlx::query(
        "INSERT INTO auth_session (token_hash, created_at, expires_at, ip, user_agent, user_id) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(token_hash(&token))
    .bind(Utc::now().to_rfc3339())
    .bind(expires_at)
    .bind(ip)
    .bind(user_agent)
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok((token, expires_at))
}

/// A live session: `Some(user_id)` (`None` inside = no user, acts as the owner).
pub async fn session_user(
    pool: &SqlitePool,
    token: &str,
    now: i64,
) -> Result<Option<Option<i64>>, AppError> {
    let row: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT user_id FROM auth_session WHERE token_hash = ? AND expires_at > ?")
            .bind(token_hash(token))
            .bind(now)
            .fetch_optional(pool)
            .await
            .map_err(db_err)?;
    Ok(row.map(|(u,)| u))
}

/// True if the token belongs to a live (unexpired) session.
pub async fn session_valid(pool: &SqlitePool, token: &str, now: i64) -> Result<bool, AppError> {
    Ok(session_user(pool, token, now).await?.is_some())
}

pub async fn delete_session(pool: &SqlitePool, token: &str) -> Result<(), AppError> {
    sqlx::query("DELETE FROM auth_session WHERE token_hash = ?")
        .bind(token_hash(token))
        .execute(pool)
        .await
        .map_err(db_err)?;
    Ok(())
}

/// Sign a person out everywhere, optionally keeping one session (the caller's own).
/// Sessions with no user belong to the owner.
pub async fn delete_user_sessions(
    pool: &SqlitePool,
    user_id: i64,
    keep_token: Option<&str>,
) -> Result<u64, AppError> {
    let is_owner = users::get(pool, user_id)
        .await?
        .is_some_and(|u| u.role == Role::Owner);
    let keep = keep_token.map(token_hash).unwrap_or_default();
    Ok(sqlx::query(
        "DELETE FROM auth_session WHERE (user_id = ? OR (? AND user_id IS NULL)) \
           AND token_hash <> ?",
    )
    .bind(user_id)
    .bind(is_owner)
    .bind(keep)
    .execute(pool)
    .await
    .map_err(db_err)?
    .rows_affected())
}

pub async fn purge_expired_sessions(pool: &SqlitePool, now: i64) -> Result<u64, AppError> {
    Ok(
        sqlx::query("DELETE FROM auth_session WHERE expires_at <= ?")
            .bind(now)
            .execute(pool)
            .await
            .map_err(db_err)?
            .rows_affected(),
    )
}

// ---------------------------------------------------------------------------
// API keys
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct ApiKeyRow {
    id: i64,
    name: String,
    prefix: String,
    created_at: String,
    last_used_at: Option<String>,
    printer_id: Option<i64>,
}

impl From<ApiKeyRow> for ApiKey {
    fn from(r: ApiKeyRow) -> Self {
        ApiKey {
            id: r.id,
            name: r.name,
            prefix: r.prefix,
            created_at: r.created_at,
            last_used_at: r.last_used_at,
            printer_id: r.printer_id,
        }
    }
}

/// Create an API key with no user (acts as the owner); returns the record and the
/// plaintext key (shown once).
pub async fn create_api_key(pool: &SqlitePool, name: &str) -> Result<(ApiKey, String), AppError> {
    create_user_api_key(pool, name, None).await
}

/// Create an API key that acts as `user_id` (never more than that person may do).
pub async fn create_user_api_key(
    pool: &SqlitePool,
    name: &str,
    user_id: Option<i64>,
) -> Result<(ApiKey, String), AppError> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(AppError::InvalidInput(
            "key name must be 1–64 characters".into(),
        ));
    }
    let mut conn = pool.acquire().await.map_err(db_err)?;
    insert_api_key(&mut conn, name, None, user_id).await
}

/// The slicer key of one printer: uploads made with it go to that printer. The
/// printer has one at a time, so making a new one revokes the old one.
pub async fn create_printer_key(
    pool: &SqlitePool,
    printer_id: i64,
    printer_name: &str,
) -> Result<(ApiKey, String), AppError> {
    create_user_printer_key(pool, printer_id, printer_name, None).await
}

/// [`create_printer_key`], acting as `user_id`.
pub async fn create_user_printer_key(
    pool: &SqlitePool,
    printer_id: i64,
    printer_name: &str,
    user_id: Option<i64>,
) -> Result<(ApiKey, String), AppError> {
    let mut name = String::from("Slicer: ");
    for c in printer_name.trim().chars() {
        if name.len() + c.len_utf8() > 64 {
            break;
        }
        name.push(c);
    }
    let mut tx = pool.begin().await.map_err(db_err)?;
    sqlx::query("UPDATE api_key SET revoked_at = ? WHERE printer_id = ? AND revoked_at IS NULL")
        .bind(Utc::now().to_rfc3339())
        .bind(printer_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    let made = insert_api_key(&mut tx, &name, Some(printer_id), user_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(made)
}

async fn insert_api_key(
    conn: &mut SqliteConnection,
    name: &str,
    printer_id: Option<i64>,
    user_id: Option<i64>,
) -> Result<(ApiKey, String), AppError> {
    let key = random_token(API_KEY_PREFIX)?;
    let prefix: String = key.chars().take(API_KEY_PREFIX.len() + 6).collect();
    let id = sqlx::query(
        "INSERT INTO api_key (name, prefix, key_hash, created_at, printer_id, user_id) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(name)
    .bind(&prefix)
    .bind(token_hash(&key))
    .bind(Utc::now().to_rfc3339())
    .bind(printer_id)
    .bind(user_id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?
    .last_insert_rowid();
    let row: ApiKeyRow = sqlx::query_as(
        "SELECT id, name, prefix, created_at, last_used_at, printer_id FROM api_key WHERE id = ?",
    )
    .bind(id)
    .fetch_one(conn)
    .await
    .map_err(db_err)?;
    Ok((row.into(), key))
}

pub async fn list_api_keys(pool: &SqlitePool) -> Result<Vec<ApiKey>, AppError> {
    let rows: Vec<ApiKeyRow> = sqlx::query_as(
        "SELECT id, name, prefix, created_at, last_used_at, printer_id FROM api_key \
         WHERE revoked_at IS NULL ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// One person's active keys. Keys with no user belong to the owner.
pub async fn list_user_api_keys(
    pool: &SqlitePool,
    user_id: i64,
    is_owner: bool,
) -> Result<Vec<ApiKey>, AppError> {
    let rows: Vec<ApiKeyRow> = sqlx::query_as(
        "SELECT id, name, prefix, created_at, last_used_at, printer_id FROM api_key \
         WHERE revoked_at IS NULL AND (user_id = ? OR (? AND user_id IS NULL)) ORDER BY id",
    )
    .bind(user_id)
    .bind(is_owner)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Who an active key acts as: `Some(None)` = no user (the owner), `None` = no such key.
pub async fn api_key_user(pool: &SqlitePool, id: i64) -> Result<Option<Option<i64>>, AppError> {
    let row: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT user_id FROM api_key WHERE id = ? AND revoked_at IS NULL")
            .bind(id)
            .fetch_optional(pool)
            .await
            .map_err(db_err)?;
    Ok(row.map(|(u,)| u))
}

pub async fn revoke_api_key(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let n = sqlx::query("UPDATE api_key SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err)?
        .rows_affected();
    if n == 0 {
        return Err(AppError::NotFound(format!("api key {id}")));
    }
    Ok(())
}

/// Name of an active key (for audit lines); `None` once revoked.
pub async fn api_key_name(pool: &SqlitePool, id: i64) -> Result<Option<String>, AppError> {
    sqlx::query_scalar("SELECT name FROM api_key WHERE id = ? AND revoked_at IS NULL")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db_err)
}

/// An active key that a request presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, FromRow)]
pub struct CheckedKey {
    pub id: i64,
    /// Set for a printer's slicer key.
    pub printer_id: Option<i64>,
    /// The person the key acts as (`None`: the owner).
    pub user_id: Option<i64>,
}

/// The active key matching `key`, marking it used.
pub async fn check_api_key(pool: &SqlitePool, key: &str) -> Result<Option<CheckedKey>, AppError> {
    let found: Option<CheckedKey> = sqlx::query_as(
        "SELECT id, printer_id, user_id FROM api_key WHERE key_hash = ? AND revoked_at IS NULL",
    )
    .bind(token_hash(key))
    .fetch_optional(pool)
    .await
    .map_err(db_err)?;
    if let Some(k) = found {
        sqlx::query("UPDATE api_key SET last_used_at = ? WHERE id = ?")
            .bind(Utc::now().to_rfc3339())
            .bind(k.id)
            .execute(pool)
            .await
            .map_err(db_err)?;
    }
    Ok(found)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> (crate::db::ForemanDb, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = crate::db::ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        (db, dir)
    }

    #[test]
    fn argon2id_hash_and_verify() {
        let h = hash_password("correct horse battery").expect("hash");
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong password!", &h));
        assert!(!verify_password("x", "not-a-phc-string"));
    }

    #[test]
    fn password_rules() {
        assert!(check_password_rules("123456789").is_err());
        assert!(check_password_rules("1234567890").is_ok());
    }

    #[test]
    fn setup_code_format() {
        let c = generate_setup_code().expect("code");
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        assert!(c
            .chars()
            .filter(|ch| *ch != '-')
            .all(|ch| "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(ch)));
    }

    #[tokio::test]
    async fn single_admin_and_login() {
        let (db, _d) = db().await;
        assert!(!has_admin(&db.pool).await.expect("q"));
        assert!(create_admin(&db.pool, "admin", "short").await.is_err());
        create_admin(&db.pool, "admin", "long enough pw")
            .await
            .expect("create");
        assert!(has_admin(&db.pool).await.expect("q"));
        assert!(create_admin(&db.pool, "other", "long enough pw")
            .await
            .is_err());
        assert!(check_login(&db.pool, "admin", "long enough pw")
            .await
            .expect("q"));
        assert!(!check_login(&db.pool, "admin", "wrong password")
            .await
            .expect("q"));
        assert!(!check_login(&db.pool, "root", "long enough pw")
            .await
            .expect("q"));
        let stored = get_admin(&db.pool).await.expect("q").expect("admin").1;
        assert!(!stored.contains("long enough pw"));
    }

    #[tokio::test]
    async fn session_expiry_and_logout() {
        let (db, _d) = db().await;
        let now = Utc::now().timestamp();
        let (tok, exp) = create_session(&db.pool, 3600, None, None).await.expect("s");
        assert!(tok.starts_with(SESSION_TOKEN_PREFIX));
        assert!(session_valid(&db.pool, &tok, now).await.expect("q"));
        assert!(
            !session_valid(&db.pool, &tok, exp).await.expect("q"),
            "expired at expires_at"
        );
        assert!(!session_valid(&db.pool, "fms_bogus", now).await.expect("q"));
        delete_session(&db.pool, &tok).await.expect("del");
        assert!(!session_valid(&db.pool, &tok, now).await.expect("q"));

        let (old, _) = create_session(&db.pool, -1, None, None).await.expect("s");
        assert_eq!(
            purge_expired_sessions(&db.pool, now).await.expect("purge"),
            1
        );
        assert!(!session_valid(&db.pool, &old, now - 10).await.expect("q"));
    }

    #[tokio::test]
    async fn reset_admin_signs_everyone_out() {
        let (db, _d) = db().await;
        create_admin(&db.pool, "admin", "first password")
            .await
            .expect("c");
        let (tok, _) = create_session(&db.pool, 3600, None, None).await.expect("s");
        reset_admin(&db.pool, "admin", "second password")
            .await
            .expect("reset");
        assert!(!session_valid(&db.pool, &tok, Utc::now().timestamp())
            .await
            .expect("q"));
        assert!(check_login(&db.pool, "admin", "second password")
            .await
            .expect("q"));
    }

    #[tokio::test]
    async fn api_keys_hashed_and_revocable() {
        let (db, _d) = db().await;
        let (key, plain) = create_api_key(&db.pool, "OrcaSlicer").await.expect("k");
        assert!(plain.starts_with(API_KEY_PREFIX));
        assert!(plain.starts_with(&key.prefix));
        let stored: String = sqlx::query_scalar("SELECT key_hash FROM api_key")
            .fetch_one(&db.pool)
            .await
            .expect("q");
        assert_ne!(stored, plain);
        assert_eq!(
            check_api_key(&db.pool, &plain).await.expect("q"),
            Some(CheckedKey {
                id: key.id,
                printer_id: None,
                user_id: None,
            })
        );
        assert_eq!(check_api_key(&db.pool, "fmk_nope").await.expect("q"), None);
        revoke_api_key(&db.pool, key.id).await.expect("revoke");
        assert_eq!(check_api_key(&db.pool, &plain).await.expect("q"), None);
        assert!(list_api_keys(&db.pool).await.expect("q").is_empty());
    }

    #[tokio::test]
    async fn printer_key_is_replaced_and_goes_with_its_printer() {
        let (db, _d) = db().await;
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) \
             VALUES (3, 'Sim', 'moonraker', '[]', 'x', 'x')",
        )
        .execute(&db.pool)
        .await
        .expect("printer");
        let (old, old_plain) = create_printer_key(&db.pool, 3, &"Å".repeat(80))
            .await
            .expect("k");
        assert!(old.name.starts_with("Slicer: Å") && old.name.len() <= 64);
        assert_eq!(old.printer_id, Some(3));
        let (new, plain) = create_printer_key(&db.pool, 3, "Sim").await.expect("k2");
        assert_eq!(check_api_key(&db.pool, &old_plain).await.expect("q"), None);
        assert_eq!(
            check_api_key(&db.pool, &plain).await.expect("q"),
            Some(CheckedKey {
                id: new.id,
                printer_id: Some(3),
                user_id: None,
            })
        );
        // Printer ids are reused, so the key must not survive its printer.
        sqlx::query("DELETE FROM printer WHERE id = 3")
            .execute(&db.pool)
            .await
            .expect("delete");
        assert_eq!(check_api_key(&db.pool, &plain).await.expect("q"), None);
        assert!(list_api_keys(&db.pool).await.expect("q").is_empty());
    }
}
