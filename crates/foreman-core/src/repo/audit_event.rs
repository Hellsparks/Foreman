//! `audit_event`: who did what (doc 22). One row per mutating request and per change
//! to people. Kept [`KEEP_DAYS`] days.

use chrono::{Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::error::AppError;

pub const KEEP_DAYS: i64 = 180;

fn db_err(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

/// One thing to record.
#[derive(Debug, Clone, Default)]
pub struct NewEvent<'a> {
    pub user_id: Option<i64>,
    pub username: Option<&'a str>,
    /// `session`, `api_key`, `mcp` or `system`.
    pub via: &'a str,
    /// `POST /api/printers/{id}/commands/{kind}` or `user.create`.
    pub action: &'a str,
    /// The concrete path or `user:7`.
    pub target: Option<&'a str>,
    pub summary: &'a str,
    pub ip: Option<&'a str>,
}

pub async fn insert(pool: &SqlitePool, e: NewEvent<'_>) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO audit_event (at, user_id, username, via, action, target, summary, ip) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Utc::now().to_rfc3339())
    .bind(e.user_id)
    .bind(e.username)
    .bind(e.via)
    .bind(e.action)
    .bind(e.target)
    .bind(e.summary)
    .bind(e.ip)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, FromRow, TS)]
#[ts(export)]
pub struct AuditEvent {
    #[ts(type = "number")]
    pub id: i64,
    pub at: String,
    #[ts(type = "number | null")]
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub via: String,
    pub action: String,
    pub target: Option<String>,
    pub summary: String,
    pub ip: Option<String>,
}

/// Newest first; `user_id` filters to one person; `before_id` pages.
pub async fn list(
    pool: &SqlitePool,
    user_id: Option<i64>,
    before_id: Option<i64>,
    limit: i64,
) -> Result<Vec<AuditEvent>, AppError> {
    sqlx::query_as(
        "SELECT id, at, user_id, username, via, action, target, summary, ip FROM audit_event \
         WHERE (? IS NULL OR user_id = ?) AND (? IS NULL OR id < ?) ORDER BY id DESC LIMIT ?",
    )
    .bind(user_id)
    .bind(user_id)
    .bind(before_id)
    .bind(before_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await
    .map_err(db_err)
}

/// Drop rows older than [`KEEP_DAYS`].
pub async fn purge_old(pool: &SqlitePool) -> Result<u64, AppError> {
    let cutoff = (Utc::now() - Duration::days(KEEP_DAYS)).to_rfc3339();
    Ok(sqlx::query("DELETE FROM audit_event WHERE at < ?")
        .bind(cutoff)
        .execute(pool)
        .await
        .map_err(db_err)?
        .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn insert_list_filter_and_purge() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = crate::db::ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        for (uid, action) in [(Some(1), "a"), (Some(2), "b"), (Some(1), "c")] {
            insert(
                &db.pool,
                NewEvent {
                    user_id: uid,
                    via: "session",
                    action,
                    ..Default::default()
                },
            )
            .await
            .expect("insert");
        }
        let all = list(&db.pool, None, None, 50).await.expect("q");
        assert_eq!(
            all.iter().map(|e| e.action.as_str()).collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
        let mine = list(&db.pool, Some(1), None, 50).await.expect("q");
        assert_eq!(mine.len(), 2);
        let page = list(&db.pool, None, Some(all[0].id), 1).await.expect("q");
        assert_eq!(page[0].action, "b");
        sqlx::query("UPDATE audit_event SET at = '2000-01-01T00:00:00Z' WHERE action = 'a'")
            .execute(&db.pool)
            .await
            .expect("age");
        assert_eq!(purge_old(&db.pool).await.expect("purge"), 1);
    }
}
