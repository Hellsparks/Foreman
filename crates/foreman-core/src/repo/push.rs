//! Web Push subscriptions (`push_subscription`).

use chrono::Utc;
use sqlx::{sqlite::SqliteRow, Row as _, SqlitePool};

use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct PushSubscription {
    pub id: i64,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub origin: String,
    pub label: String,
    /// Event kinds this device wants.
    pub events: Vec<String>,
    pub created_at: String,
    pub last_ok_at: Option<String>,
    pub last_error: Option<String>,
}

/// What a browser hands over when it subscribes. `events` None keeps the
/// device's earlier choice (or `default_events` for a new one).
#[derive(Debug, Clone)]
pub struct NewSubscription<'a> {
    pub endpoint: &'a str,
    pub p256dh: &'a str,
    pub auth: &'a str,
    pub origin: &'a str,
    pub label: &'a str,
    pub events: Option<&'a [String]>,
    pub default_events: &'a [String],
}

fn db(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn row(r: &SqliteRow) -> Result<PushSubscription, AppError> {
    let events: String = r.try_get("events").map_err(db)?;
    Ok(PushSubscription {
        id: r.try_get("id").map_err(db)?,
        endpoint: r.try_get("endpoint").map_err(db)?,
        p256dh: r.try_get("p256dh").map_err(db)?,
        auth: r.try_get("auth").map_err(db)?,
        origin: r.try_get("origin").map_err(db)?,
        label: r.try_get("label").map_err(db)?,
        events: serde_json::from_str(&events).unwrap_or_default(),
        created_at: r.try_get("created_at").map_err(db)?,
        last_ok_at: r.try_get("last_ok_at").map_err(db)?,
        last_error: r.try_get("last_error").map_err(db)?,
    })
}

fn json(events: &[String]) -> Result<String, AppError> {
    serde_json::to_string(events).map_err(|e| AppError::Internal(e.to_string()))
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<PushSubscription>, AppError> {
    sqlx::query("SELECT * FROM push_subscription ORDER BY id")
        .fetch_all(pool)
        .await
        .map_err(db)?
        .iter()
        .map(row)
        .collect()
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<PushSubscription, AppError> {
    let r = sqlx::query("SELECT * FROM push_subscription WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db)?
        .ok_or_else(|| AppError::NotFound(format!("push subscription {id}")))?;
    row(&r)
}

/// Add a device, or refresh the one with the same endpoint.
pub async fn upsert(
    pool: &SqlitePool,
    new: &NewSubscription<'_>,
) -> Result<PushSubscription, AppError> {
    let events = json(new.events.unwrap_or(new.default_events))?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO push_subscription (endpoint, p256dh, auth, origin, label, events, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(endpoint) DO UPDATE SET p256dh = excluded.p256dh, auth = excluded.auth, \
           origin = excluded.origin, label = excluded.label, last_error = NULL, \
           events = CASE WHEN ? THEN excluded.events ELSE events END \
         RETURNING id",
    )
    .bind(new.endpoint)
    .bind(new.p256dh)
    .bind(new.auth)
    .bind(new.origin)
    .bind(new.label)
    .bind(events)
    .bind(Utc::now().to_rfc3339())
    .bind(new.events.is_some())
    .fetch_one(pool)
    .await
    .map_err(db)?;
    get(pool, id).await
}

pub async fn set_events(
    pool: &SqlitePool,
    id: i64,
    events: &[String],
) -> Result<PushSubscription, AppError> {
    sqlx::query("UPDATE push_subscription SET events = ? WHERE id = ?")
        .bind(json(events)?)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    get(pool, id).await
}

pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    sqlx::query("DELETE FROM push_subscription WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

/// Record how the last send went: `None` = accepted by the push service.
pub async fn mark(pool: &SqlitePool, id: i64, error: Option<&str>) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE push_subscription SET last_error = ?, \
         last_ok_at = CASE WHEN ? IS NULL THEN ? ELSE last_ok_at END WHERE id = ?",
    )
    .bind(error)
    .bind(error)
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn upsert_keeps_the_event_choice_unless_given() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pool = crate::db::ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db")
            .pool;
        let defaults = vec!["error".to_owned()];
        let mut new = NewSubscription {
            endpoint: "https://web.push.apple.com/abc",
            p256dh: "k",
            auth: "a",
            origin: "https://farm.ts.net",
            label: "Phone",
            events: None,
            default_events: &defaults,
        };
        let first = upsert(&pool, &new).await.expect("insert");
        assert_eq!(first.events, defaults);
        set_events(&pool, first.id, &["offline".to_owned()])
            .await
            .expect("set");
        new.label = "Phone 2";
        let again = upsert(&pool, &new).await.expect("update");
        assert_eq!(again.id, first.id);
        assert_eq!(again.label, "Phone 2");
        assert_eq!(again.events, vec!["offline".to_owned()]);

        mark(&pool, first.id, Some("410")).await.expect("mark");
        assert_eq!(
            get(&pool, first.id).await.expect("get").last_error,
            Some("410".to_owned())
        );
        mark(&pool, first.id, None).await.expect("mark ok");
        let ok = get(&pool, first.id).await.expect("get");
        assert!(ok.last_ok_at.is_some() && ok.last_error.is_none());
        delete(&pool, first.id).await.expect("delete");
        assert!(list(&pool).await.expect("list").is_empty());
    }
}
