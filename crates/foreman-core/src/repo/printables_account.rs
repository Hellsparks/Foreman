//! A person's own Printables sign-in (doc 24 W6b), table `printables_account`.
//!
//! One per person (`user_id` `None` = the desktop app before people are set up). The
//! token column holds a value sealed with `SecretBox`; it is read only by
//! [`sealed_token`] and is never part of [`PrintablesSignIn`].

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use ts_rs::TS;

use crate::error::AppError;

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn dt(s: Option<String>) -> Option<DateTime<Utc>> {
    s.and_then(|v| v.parse().ok())
}

/// A person's Printables sign-in as the API shows it. Never carries the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct PrintablesSignIn {
    /// When the token stops working, if it says.
    pub expires_at: Option<DateTime<Utc>>,
    /// Printables refused it: sign in again.
    pub rejected_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl PrintablesSignIn {
    /// Usable now: not refused and not past its expiry.
    pub fn usable(&self, now: DateTime<Utc>) -> bool {
        self.rejected_at.is_none() && self.expires_at.is_none_or(|e| e > now)
    }
}

pub async fn get(
    pool: &SqlitePool,
    user_id: Option<i64>,
) -> Result<Option<PrintablesSignIn>, AppError> {
    let row = sqlx::query(
        "SELECT expires_at, rejected_at, updated_at FROM printables_account WHERE user_id IS ?",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    row.map(|r| {
        Ok(PrintablesSignIn {
            expires_at: dt(r.try_get("expires_at").map_err(db)?),
            rejected_at: dt(r.try_get("rejected_at").map_err(db)?),
            updated_at: dt(r.try_get("updated_at").map_err(db)?).unwrap_or_else(Utc::now),
        })
    })
    .transpose()
}

/// The sealed token (open it with `SecretBox`).
pub async fn sealed_token(
    pool: &SqlitePool,
    user_id: Option<i64>,
) -> Result<Option<String>, AppError> {
    sqlx::query_scalar("SELECT token FROM printables_account WHERE user_id IS ?")
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .map_err(db)
}

/// Store (or replace) a person's sign-in. Clears an earlier refusal.
pub async fn set(
    pool: &SqlitePool,
    user_id: Option<i64>,
    sealed: &str,
    expires_at: Option<DateTime<Utc>>,
) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query("DELETE FROM printables_account WHERE user_id IS ?")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    sqlx::query(
        "INSERT INTO printables_account (user_id, token, expires_at, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(sealed)
    .bind(expires_at.map(|e| e.to_rfc3339()))
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)
}

/// Printables refused the token. Returns true if it was not marked before.
pub async fn mark_rejected(pool: &SqlitePool, user_id: Option<i64>) -> Result<bool, AppError> {
    let done = sqlx::query(
        "UPDATE printables_account SET rejected_at = ? \
         WHERE user_id IS ? AND rejected_at IS NULL",
    )
    .bind(Utc::now().to_rfc3339())
    .bind(user_id)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(done.rows_affected() > 0)
}

/// Sign out: forget the token.
pub async fn remove(pool: &SqlitePool, user_id: Option<i64>) -> Result<bool, AppError> {
    let done = sqlx::query("DELETE FROM printables_account WHERE user_id IS ?")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ForemanDb;

    #[tokio::test]
    async fn one_sign_in_per_person() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let pool = ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db")
            .pool;
        let ann: i64 = sqlx::query_scalar(
            "INSERT INTO user (username, password_hash, role, created_at) \
             VALUES ('ann', 'x', 'operator', '2026-12-17T00:00:00Z') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("ann");
        let now = Utc::now();
        assert_eq!(get(&pool, Some(ann)).await.expect("none"), None);
        set(
            &pool,
            Some(ann),
            "enc:v1:a",
            Some(now + chrono::Duration::hours(2)),
        )
        .await
        .expect("set");
        set(&pool, None, "enc:v1:desk", None)
            .await
            .expect("desktop");
        let a = get(&pool, Some(ann)).await.expect("a").expect("some");
        assert!(a.usable(now));
        assert!(!a.usable(now + chrono::Duration::hours(3)));
        assert_eq!(
            sealed_token(&pool, Some(ann)).await.expect("t").as_deref(),
            Some("enc:v1:a")
        );
        assert!(mark_rejected(&pool, Some(ann)).await.expect("r"));
        assert!(!mark_rejected(&pool, Some(ann)).await.expect("once"));
        assert!(!get(&pool, Some(ann))
            .await
            .expect("a")
            .expect("s")
            .usable(now));
        // A new sign-in replaces the old one and clears the refusal.
        set(&pool, Some(ann), "enc:v1:b", None)
            .await
            .expect("again");
        assert!(get(&pool, Some(ann))
            .await
            .expect("a")
            .expect("s")
            .usable(now));
        // The desktop row is separate.
        assert_eq!(
            sealed_token(&pool, None).await.expect("t").as_deref(),
            Some("enc:v1:desk")
        );
        // Removing the person removes their sign-in.
        sqlx::query("DELETE FROM user WHERE id = ?")
            .bind(ann)
            .execute(&pool)
            .await
            .expect("delete");
        assert_eq!(sealed_token(&pool, Some(ann)).await.expect("t"), None);
        assert!(remove(&pool, None).await.expect("rm"));
    }
}
