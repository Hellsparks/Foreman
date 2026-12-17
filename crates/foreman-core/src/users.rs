//! People (doc 22): the `user` table, invite and password-reset links (`user_link`).
//! Rules that need the caller (assign at or below your own role, owner untouchable,
//! never zero active admins) are checked here too, so every caller gets them.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;

use crate::{
    auth::{check_password_rules, hash_password, random_token, token_hash},
    error::AppError,
    permissions::Role,
};

/// Invite and reset links work this long (doc 22 W1).
pub const LINK_TTL_SECS: i64 = 48 * 3600;
pub const LINK_TOKEN_PREFIX: &str = "fmi_";
const MAX_NAME: usize = 64;

fn db_err(e: sqlx::Error) -> AppError {
    AppError::Database(e.to_string())
}

fn unique_err(username: &str) -> impl Fn(sqlx::Error) -> AppError + '_ {
    move |e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            AppError::InvalidInput(format!("the username {username} is taken"))
        }
        e => db_err(e),
    }
}

/// Trimmed username: 1–64 characters, no spaces or control characters.
pub fn check_username(username: &str) -> Result<String, AppError> {
    let u = username.trim();
    if u.is_empty() || u.chars().count() > MAX_NAME {
        return Err(AppError::InvalidInput(
            "username must be 1–64 characters".into(),
        ));
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::InvalidInput(
            "username can't contain spaces".into(),
        ));
    }
    Ok(u.to_owned())
}

fn check_display_name(name: &str) -> Result<String, AppError> {
    let n = name.trim();
    if n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(
            "name must be at most 64 characters".into(),
        ));
    }
    Ok(n.to_owned())
}

fn parse_time(s: &Option<String>) -> Option<DateTime<Utc>> {
    s.as_deref()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
}

/// Normalise an optional "access ends" time to RFC 3339 UTC.
fn check_time(s: Option<&str>) -> Result<Option<String>, AppError> {
    match s.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(t) => DateTime::parse_from_rfc3339(t)
            .map(|d| Some(d.with_timezone(&Utc).to_rfc3339()))
            .map_err(|_| AppError::InvalidInput(format!("not a time: {t}"))),
    }
}

/// A person, as listed in Settings → People.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, FromRow)]
#[ts(export)]
pub struct User {
    #[ts(type = "number")]
    pub id: i64,
    pub username: String,
    pub display_name: String,
    #[sqlx(try_from = "String")]
    pub role: Role,
    pub all_printers: bool,
    pub expires_at: Option<String>,
    pub disabled_at: Option<String>,
    pub must_change_password: bool,
    #[ts(type = "number | null")]
    pub created_by: Option<i64>,
    pub created_at: String,
    pub last_seen_at: Option<String>,
}

impl TryFrom<String> for Role {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Role::from_id(&s).ok_or_else(|| format!("unknown role {s}"))
    }
}

impl User {
    /// Not disabled and access not ended.
    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.disabled_at.is_none() && parse_time(&self.expires_at).is_none_or(|t| t > now)
    }

    /// `display_name`, else `username`.
    pub fn name(&self) -> &str {
        if self.display_name.is_empty() {
            &self.username
        } else {
            &self.display_name
        }
    }
}

const COLS: &str = "id, username, display_name, role, all_printers, expires_at, disabled_at, \
                    must_change_password, created_by, created_at, last_seen_at";

pub async fn get(pool: &SqlitePool, id: i64) -> Result<Option<User>, AppError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM user WHERE id = ?"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err)
}

pub async fn owner(pool: &SqlitePool) -> Result<Option<User>, AppError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM user WHERE role = 'owner'"
    )))
    .fetch_optional(pool)
    .await
    .map_err(db_err)
}

/// Owner first, then by role, then by name.
pub async fn list(pool: &SqlitePool) -> Result<Vec<User>, AppError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM user ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 \
         WHEN 'operator' THEN 2 ELSE 3 END, username COLLATE NOCASE"
    )))
    .fetch_all(pool)
    .await
    .map_err(db_err)
}

/// Mark someone seen, at most once a minute (one write, not one per request).
pub async fn touch(pool: &SqlitePool, id: i64, now: DateTime<Utc>) -> Result<(), AppError> {
    let stale = (now - Duration::seconds(60)).to_rfc3339();
    sqlx::query(
        "UPDATE user SET last_seen_at = ? WHERE id = ? AND (last_seen_at IS NULL OR last_seen_at < ?)",
    )
    .bind(now.to_rfc3339())
    .bind(id)
    .bind(stale)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Active Owners and Admins.
async fn active_admins(pool: &SqlitePool) -> Result<Vec<User>, AppError> {
    let now = Utc::now();
    Ok(list(pool)
        .await?
        .into_iter()
        .filter(|u| u.role.is_admin() && u.is_active(now))
        .collect())
}

/// Who is making a change to people: their id and role.
#[derive(Debug, Clone, Copy)]
pub struct Actor {
    pub id: Option<i64>,
    pub role: Role,
}

/// Can `actor` change `target` at all? Nobody changes the owner from here (the owner
/// edits their own password and name elsewhere; `reset-admin` from the terminal), and
/// nobody changes someone ranked above them.
fn may_manage(actor: Actor, target: &User) -> Result<(), AppError> {
    if target.role == Role::Owner {
        return Err(AppError::Forbidden(
            "the owner can't be changed here".into(),
        ));
    }
    if target.role.rank() > actor.role.rank() {
        return Err(AppError::Forbidden(format!(
            "only someone at {} level or above can change {}",
            target.role.label(),
            target.username
        )));
    }
    Ok(())
}

fn may_assign(actor: Actor, role: Role) -> Result<(), AppError> {
    if role.assignable_by(actor.role) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "you can't give someone the {} role",
            role.label()
        )))
    }
}

/// A new person made directly (temporary password instead of an invite link).
#[derive(Debug, Clone)]
pub struct NewUser<'a> {
    pub username: &'a str,
    pub display_name: &'a str,
    pub password: &'a str,
    pub role: Role,
    pub expires_at: Option<&'a str>,
    pub must_change_password: bool,
}

pub async fn create(pool: &SqlitePool, actor: Actor, n: NewUser<'_>) -> Result<User, AppError> {
    may_assign(actor, n.role)?;
    let username = check_username(n.username)?;
    let display = check_display_name(n.display_name)?;
    check_password_rules(n.password)?;
    let expires = check_time(n.expires_at)?;
    let hash = hash_password(n.password)?;
    let id = sqlx::query(
        "INSERT INTO user (username, display_name, password_hash, role, expires_at, \
           must_change_password, created_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&username)
    .bind(&display)
    .bind(&hash)
    .bind(n.role.id())
    .bind(expires)
    .bind(n.must_change_password)
    .bind(actor.id)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .map_err(unique_err(&username))?
    .last_insert_rowid();
    get(pool, id)
        .await?
        .ok_or_else(|| AppError::Internal("new user vanished".into()))
}

/// Changes to a person; `None` = leave as is.
#[derive(Debug, Clone, Default)]
pub struct UserPatch {
    pub display_name: Option<String>,
    pub role: Option<Role>,
    pub disabled: Option<bool>,
    /// `Some(None)` clears the end date.
    pub expires_at: Option<Option<String>>,
}

/// What [`update`] did, so the caller can sign the person out when needed.
#[derive(Debug, Clone)]
pub struct Updated {
    pub user: User,
    /// Role changed, disabled, or access ended: their sessions must go.
    pub sign_out: bool,
    pub changes: Vec<String>,
}

pub async fn update(
    pool: &SqlitePool,
    actor: Actor,
    id: i64,
    p: UserPatch,
) -> Result<Updated, AppError> {
    let before = get(pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("person {id}")))?;
    may_manage(actor, &before)?;
    if let Some(role) = p.role {
        may_assign(actor, role)?;
    }
    let display = p
        .display_name
        .as_deref()
        .map(check_display_name)
        .transpose()?;
    let expires = match &p.expires_at {
        Some(e) => Some(check_time(e.as_deref())?),
        None => None,
    };
    let now = Utc::now();
    let mut after = before.clone();
    let mut changes = Vec::new();
    if let Some(d) = display.filter(|d| *d != before.display_name) {
        changes.push(format!("name → {d}"));
        after.display_name = d;
    }
    if let Some(r) = p.role.filter(|r| *r != before.role) {
        changes.push(format!("role {} → {}", before.role.id(), r.id()));
        after.role = r;
    }
    match p.disabled {
        Some(true) if before.disabled_at.is_none() => {
            changes.push("disabled".into());
            after.disabled_at = Some(now.to_rfc3339());
        }
        Some(false) if before.disabled_at.is_some() => {
            changes.push("enabled".into());
            after.disabled_at = None;
        }
        _ => {}
    }
    if let Some(e) = expires.filter(|e| *e != before.expires_at) {
        changes.push(match &e {
            Some(t) => format!("access ends {t}"),
            None => "access no longer ends".into(),
        });
        after.expires_at = e;
    }
    // Never leave the server without an active Owner/Admin.
    if before.role.is_admin()
        && before.is_active(now)
        && !(after.role.is_admin() && after.is_active(now))
    {
        let left = active_admins(pool)
            .await?
            .into_iter()
            .filter(|u| u.id != id)
            .count();
        if left == 0 {
            return Err(AppError::Conflict(
                "that would leave nobody who can manage Foreman".into(),
            ));
        }
    }
    sqlx::query(
        "UPDATE user SET display_name = ?, role = ?, disabled_at = ?, expires_at = ? WHERE id = ?",
    )
    .bind(&after.display_name)
    .bind(after.role.id())
    .bind(&after.disabled_at)
    .bind(&after.expires_at)
    .bind(id)
    .execute(pool)
    .await
    .map_err(db_err)?;
    let sign_out = after.role != before.role || !after.is_active(now);
    Ok(Updated {
        user: after,
        sign_out,
        changes,
    })
}

/// Delete a person; their sessions, keys and links go with them (foreign keys).
pub async fn delete(pool: &SqlitePool, actor: Actor, id: i64) -> Result<User, AppError> {
    let u = get(pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("person {id}")))?;
    may_manage(actor, &u)?;
    if actor.id == Some(id) {
        return Err(AppError::Conflict("you can't delete yourself".into()));
    }
    if u.role.is_admin() && u.is_active(Utc::now()) {
        let left = active_admins(pool)
            .await?
            .into_iter()
            .filter(|a| a.id != id)
            .count();
        if left == 0 {
            return Err(AppError::Conflict(
                "that would leave nobody who can manage Foreman".into(),
            ));
        }
    }
    sqlx::query("DELETE FROM user WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err)?;
    Ok(u)
}

/// Set someone's password (own change, reset link, or a temporary one).
pub async fn set_password(
    pool: &SqlitePool,
    id: i64,
    password: &str,
    must_change: bool,
) -> Result<(), AppError> {
    check_password_rules(password)?;
    let hash = hash_password(password)?;
    let n = sqlx::query("UPDATE user SET password_hash = ?, must_change_password = ? WHERE id = ?")
        .bind(&hash)
        .bind(must_change)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err)?
        .rows_affected();
    if n == 0 {
        return Err(AppError::NotFound(format!("person {id}")));
    }
    // The old single-admin row follows the owner (see auth::mirror_admin_user).
    sqlx::query(
        "UPDATE admin_user SET password_hash = ?, updated_at = ? \
         WHERE id = 1 AND EXISTS (SELECT 1 FROM user WHERE id = ? AND role = 'owner')",
    )
    .bind(&hash)
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok(())
}

pub async fn password_hash(pool: &SqlitePool, id: i64) -> Result<Option<String>, AppError> {
    sqlx::query_scalar("SELECT password_hash FROM user WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db_err)
}

/// The owner's display name, for the owner themself.
pub async fn set_display_name(pool: &SqlitePool, id: i64, name: &str) -> Result<(), AppError> {
    let name = check_display_name(name)?;
    sqlx::query("UPDATE user SET display_name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Invite and reset links
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum LinkKind {
    Invite,
    Reset,
}

/// A pending invite as listed under People ("Invited").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Invite {
    #[ts(type = "number")]
    pub id: i64,
    pub display_name: String,
    pub role: Role,
    pub access_ends: Option<String>,
    #[ts(type = "number | null")]
    pub created_by: Option<i64>,
    pub created_at: String,
    /// Unix seconds.
    #[ts(type = "number")]
    pub expires_at: i64,
}

#[derive(FromRow)]
struct LinkRow {
    id: i64,
    kind: String,
    user_id: Option<i64>,
    display_name: String,
    role: Option<String>,
    access_ends: Option<String>,
    created_by: Option<i64>,
    created_at: String,
    expires_at: i64,
    used_at: Option<String>,
}

impl LinkRow {
    fn invite(self) -> Option<Invite> {
        Some(Invite {
            id: self.id,
            display_name: self.display_name,
            role: Role::from_id(self.role.as_deref()?)?,
            access_ends: self.access_ends,
            created_by: self.created_by,
            created_at: self.created_at,
            expires_at: self.expires_at,
        })
    }
}

const LINK_COLS: &str = "id, kind, user_id, display_name, role, access_ends, created_by, \
                         created_at, expires_at, used_at";

/// Unused, unexpired invites, newest first.
pub async fn list_invites(pool: &SqlitePool) -> Result<Vec<Invite>, AppError> {
    let rows: Vec<LinkRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM user_link WHERE kind = 'invite' AND used_at IS NULL \
         AND expires_at > ? ORDER BY id DESC"
    )))
    .bind(Utc::now().timestamp())
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().filter_map(LinkRow::invite).collect())
}

/// Make an invite; returns it and the plaintext token (only in this response).
pub async fn create_invite(
    pool: &SqlitePool,
    actor: Actor,
    display_name: &str,
    role: Role,
    access_ends: Option<&str>,
) -> Result<(Invite, String), AppError> {
    may_assign(actor, role)?;
    let display = check_display_name(display_name)?;
    if display.is_empty() {
        return Err(AppError::InvalidInput("give the person a name".into()));
    }
    let ends = check_time(access_ends)?;
    let token = random_token(LINK_TOKEN_PREFIX)?;
    let id = sqlx::query(
        "INSERT INTO user_link (kind, token_hash, display_name, role, access_ends, created_by, \
           created_at, expires_at) VALUES ('invite', ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(token_hash(&token))
    .bind(&display)
    .bind(role.id())
    .bind(ends)
    .bind(actor.id)
    .bind(Utc::now().to_rfc3339())
    .bind(Utc::now().timestamp() + LINK_TTL_SECS)
    .execute(pool)
    .await
    .map_err(db_err)?
    .last_insert_rowid();
    let row: LinkRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM user_link WHERE id = ?"
    )))
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    let invite = row
        .invite()
        .ok_or_else(|| AppError::Internal("new invite unreadable".into()))?;
    Ok((invite, token))
}

/// A fresh token (and 48 h) for a pending invite: "copy the link again" (the old
/// token is stored hashed and can't be shown twice).
pub async fn renew_invite(pool: &SqlitePool, actor: Actor, id: i64) -> Result<String, AppError> {
    let row: LinkRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM user_link WHERE id = ? AND kind = 'invite' AND used_at IS NULL"
    )))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppError::NotFound(format!("invite {id}")))?;
    if let Some(role) = row.role.as_deref().and_then(Role::from_id) {
        may_assign(actor, role)?;
    }
    let token = random_token(LINK_TOKEN_PREFIX)?;
    sqlx::query("UPDATE user_link SET token_hash = ?, expires_at = ? WHERE id = ?")
        .bind(token_hash(&token))
        .bind(Utc::now().timestamp() + LINK_TTL_SECS)
        .bind(id)
        .execute(pool)
        .await
        .map_err(db_err)?;
    Ok(token)
}

pub async fn cancel_invite(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let n =
        sqlx::query("DELETE FROM user_link WHERE id = ? AND kind = 'invite' AND used_at IS NULL")
            .bind(id)
            .execute(pool)
            .await
            .map_err(db_err)?
            .rows_affected();
    if n == 0 {
        return Err(AppError::NotFound(format!("invite {id}")));
    }
    Ok(())
}

/// A password-reset link for `user_id`; earlier unused ones stop working.
pub async fn create_reset(
    pool: &SqlitePool,
    actor: Actor,
    user_id: i64,
) -> Result<(String, i64), AppError> {
    let u = get(pool, user_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("person {user_id}")))?;
    may_manage(actor, &u)?;
    sqlx::query("DELETE FROM user_link WHERE kind = 'reset' AND user_id = ? AND used_at IS NULL")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(db_err)?;
    let token = random_token(LINK_TOKEN_PREFIX)?;
    let expires_at = Utc::now().timestamp() + LINK_TTL_SECS;
    sqlx::query(
        "INSERT INTO user_link (kind, token_hash, user_id, display_name, created_by, created_at, \
           expires_at) VALUES ('reset', ?, ?, ?, ?, ?, ?)",
    )
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(u.name())
    .bind(actor.id)
    .bind(Utc::now().to_rfc3339())
    .bind(expires_at)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok((token, expires_at))
}

/// What a link is for, shown before the person redeems it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct LinkInfo {
    pub kind: LinkKind,
    /// The invited person's name, or the person whose password is reset.
    pub display_name: String,
    pub role: Role,
    /// Reset: the username they sign in with.
    pub username: Option<String>,
    /// Who made the link.
    pub invited_by: Option<String>,
}

async fn live_link(pool: &SqlitePool, token: &str) -> Result<LinkRow, AppError> {
    let row: Option<LinkRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINK_COLS} FROM user_link WHERE token_hash = ?"
    )))
    .bind(token_hash(token.trim()))
    .fetch_optional(pool)
    .await
    .map_err(db_err)?;
    match row {
        Some(r) if r.used_at.is_some() => {
            Err(AppError::Conflict("this link was already used".into()))
        }
        Some(r) if r.expires_at <= Utc::now().timestamp() => Err(AppError::Conflict(
            "this link has expired; ask for a new one".into(),
        )),
        Some(r) => Ok(r),
        None => Err(AppError::NotFound("this link is not valid".into())),
    }
}

pub async fn link_info(pool: &SqlitePool, token: &str) -> Result<LinkInfo, AppError> {
    let r = live_link(pool, token).await?;
    let invited_by = match r.created_by {
        Some(id) => get(pool, id).await?.map(|u| u.name().to_owned()),
        None => None,
    };
    match r.kind.as_str() {
        "invite" => Ok(LinkInfo {
            kind: LinkKind::Invite,
            display_name: r.display_name,
            role: r
                .role
                .as_deref()
                .and_then(Role::from_id)
                .unwrap_or(Role::Viewer),
            username: None,
            invited_by,
        }),
        _ => {
            let u = get(pool, r.user_id.unwrap_or_default())
                .await?
                .ok_or_else(|| AppError::NotFound("this link is not valid".into()))?;
            Ok(LinkInfo {
                kind: LinkKind::Reset,
                display_name: u.name().to_owned(),
                role: u.role,
                username: Some(u.username),
                invited_by,
            })
        }
    }
}

/// Use a link: an invite makes the person (with the username they picked), a reset
/// sets the new password. Single use. Returns the person, ready to sign in.
pub async fn redeem_link(
    pool: &SqlitePool,
    token: &str,
    username: Option<&str>,
    password: &str,
) -> Result<(User, LinkKind), AppError> {
    let r = live_link(pool, token).await?;
    check_password_rules(password)?;
    let hash = hash_password(password)?;
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await.map_err(db_err)?;
    // Claim the link first: a second redeem in parallel finds it used.
    let claimed = sqlx::query("UPDATE user_link SET used_at = ? WHERE id = ? AND used_at IS NULL")
        .bind(&now)
        .bind(r.id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected();
    if claimed == 0 {
        return Err(AppError::Conflict("this link was already used".into()));
    }
    let (id, kind) = if r.kind == "invite" {
        let username = check_username(username.unwrap_or_default())?;
        let role = r
            .role
            .as_deref()
            .and_then(Role::from_id)
            .filter(|r| *r != Role::Owner)
            .unwrap_or(Role::Viewer);
        let id = sqlx::query(
            "INSERT INTO user (username, display_name, password_hash, role, expires_at, \
               created_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&username)
        .bind(&r.display_name)
        .bind(&hash)
        .bind(role.id())
        .bind(&r.access_ends)
        .bind(r.created_by)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(unique_err(&username))?
        .last_insert_rowid();
        (id, LinkKind::Invite)
    } else {
        let id = r
            .user_id
            .ok_or_else(|| AppError::NotFound("this link is not valid".into()))?;
        sqlx::query("UPDATE user SET password_hash = ?, must_change_password = 0 WHERE id = ?")
            .bind(&hash)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        // A new password signs out every old session.
        sqlx::query("DELETE FROM auth_session WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        (id, LinkKind::Reset)
    };
    tx.commit().await.map_err(db_err)?;
    let u = get(pool, id)
        .await?
        .ok_or_else(|| AppError::Internal("person vanished".into()))?;
    if !u.is_active(Utc::now()) {
        return Err(AppError::Forbidden("this account is disabled".into()));
    }
    Ok((u, kind))
}

/// Drop used and expired links older than a day.
pub async fn purge_links(pool: &SqlitePool) -> Result<u64, AppError> {
    Ok(sqlx::query("DELETE FROM user_link WHERE expires_at < ?")
        .bind(Utc::now().timestamp() - 24 * 3600)
        .execute(pool)
        .await
        .map_err(db_err)?
        .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth;

    async fn db() -> (crate::db::ForemanDb, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let db = crate::db::ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        (db, dir)
    }

    const PW: &str = "long enough pw";

    fn owner_actor(id: i64) -> Actor {
        Actor {
            id: Some(id),
            role: Role::Owner,
        }
    }

    async fn with_owner(pool: &SqlitePool) -> User {
        auth::create_admin(pool, "Thomas", PW).await.expect("owner");
        owner(pool).await.expect("q").expect("owner")
    }

    fn new<'a>(username: &'a str, role: Role) -> NewUser<'a> {
        NewUser {
            username,
            display_name: username,
            password: PW,
            role,
            expires_at: None,
            must_change_password: true,
        }
    }

    #[tokio::test]
    async fn owner_comes_from_setup_and_usernames_ignore_case() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        assert_eq!(o.role, Role::Owner);
        assert!(auth::check_login(&db.pool, "thomas", PW).await.expect("q"));
        let a = owner_actor(o.id);
        create(&db.pool, a, new("anna", Role::Operator))
            .await
            .expect("anna");
        let dup = create(&db.pool, a, new("ANNA", Role::Viewer)).await;
        assert!(matches!(dup, Err(AppError::InvalidInput(_))), "{dup:?}");
        assert!(create(&db.pool, a, new("two words", Role::Viewer))
            .await
            .is_err());
        // Only one owner, ever.
        assert!(create(&db.pool, a, new("boss", Role::Owner)).await.is_err());
    }

    #[tokio::test]
    async fn assign_only_at_or_below_own_level_and_owner_untouchable() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let admin = create(&db.pool, owner_actor(o.id), new("ada", Role::Admin))
            .await
            .expect("admin");
        let op = create(&db.pool, owner_actor(o.id), new("otto", Role::Operator))
            .await
            .expect("op");
        let op_actor = Actor {
            id: Some(op.id),
            role: Role::Operator,
        };
        let admin_actor = Actor {
            id: Some(admin.id),
            role: Role::Admin,
        };
        assert!(matches!(
            create(&db.pool, op_actor, new("x", Role::Admin)).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(create(&db.pool, op_actor, new("v", Role::Viewer))
            .await
            .is_ok());
        // Nobody edits the owner here, not even an admin.
        for patch in [
            UserPatch {
                disabled: Some(true),
                ..Default::default()
            },
            UserPatch {
                role: Some(Role::Viewer),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                update(&db.pool, admin_actor, o.id, patch).await,
                Err(AppError::Forbidden(_))
            ));
        }
        assert!(matches!(
            delete(&db.pool, admin_actor, o.id).await,
            Err(AppError::Forbidden(_))
        ));
        // An operator can't touch an admin.
        assert!(update(
            &db.pool,
            op_actor,
            admin.id,
            UserPatch {
                disabled: Some(true),
                ..Default::default()
            }
        )
        .await
        .is_err());
        // Role change asks for a sign-out.
        let up = update(
            &db.pool,
            admin_actor,
            op.id,
            UserPatch {
                role: Some(Role::Viewer),
                ..Default::default()
            },
        )
        .await
        .expect("demote");
        assert!(up.sign_out);
        assert_eq!(up.user.role, Role::Viewer);
    }

    #[tokio::test]
    async fn never_zero_active_admins() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let admin = create(&db.pool, owner_actor(o.id), new("ada", Role::Admin))
            .await
            .expect("admin");
        // The owner is still there, so the admin can go.
        update(
            &db.pool,
            owner_actor(o.id),
            admin.id,
            UserPatch {
                disabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .expect("disable admin");
        // Fake a server whose owner is disabled (e.g. access ended): the last active
        // admin can't be removed.
        sqlx::query("UPDATE user SET disabled_at = 'x' WHERE id = ?")
            .bind(o.id)
            .execute(&db.pool)
            .await
            .expect("q");
        update(
            &db.pool,
            owner_actor(o.id),
            admin.id,
            UserPatch {
                disabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .expect("enable admin");
        let r = update(
            &db.pool,
            owner_actor(o.id),
            admin.id,
            UserPatch {
                role: Some(Role::Operator),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(r, Err(AppError::Conflict(_))), "{r:?}");
        let r = delete(&db.pool, owner_actor(o.id), admin.id).await;
        assert!(matches!(r, Err(AppError::Conflict(_))), "{r:?}");
    }

    #[tokio::test]
    async fn invite_is_single_use_and_makes_the_person() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let (inv, token) = create_invite(&db.pool, owner_actor(o.id), "Anna", Role::Operator, None)
            .await
            .expect("invite");
        assert!(token.starts_with(LINK_TOKEN_PREFIX));
        let stored: String = sqlx::query_scalar("SELECT token_hash FROM user_link")
            .fetch_one(&db.pool)
            .await
            .expect("q");
        assert_ne!(stored, token, "stored hashed");
        assert_eq!(list_invites(&db.pool).await.expect("q"), vec![inv.clone()]);
        let info = link_info(&db.pool, &token).await.expect("info");
        assert_eq!(info.kind, LinkKind::Invite);
        assert_eq!(info.role, Role::Operator);
        assert_eq!(info.invited_by.as_deref(), Some("Thomas"));

        let (u, kind) = redeem_link(&db.pool, &token, Some("anna"), PW)
            .await
            .expect("redeem");
        assert_eq!(kind, LinkKind::Invite);
        assert_eq!(u.role, Role::Operator);
        assert_eq!(u.display_name, "Anna");
        assert_eq!(u.created_by, Some(o.id));
        assert!(matches!(
            redeem_link(&db.pool, &token, Some("anna2"), PW).await,
            Err(AppError::Conflict(_))
        ));
        assert!(list_invites(&db.pool).await.expect("q").is_empty());
        assert!(auth::check_login(&db.pool, "Anna", PW).await.expect("q"));
        assert!(matches!(
            link_info(&db.pool, "fmi_bogus").await,
            Err(AppError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn expired_and_renewed_invites() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let (inv, token) = create_invite(&db.pool, owner_actor(o.id), "Ben", Role::Viewer, None)
            .await
            .expect("invite");
        sqlx::query("UPDATE user_link SET expires_at = 1")
            .execute(&db.pool)
            .await
            .expect("q");
        assert!(matches!(
            redeem_link(&db.pool, &token, Some("ben"), PW).await,
            Err(AppError::Conflict(_))
        ));
        let fresh = renew_invite(&db.pool, owner_actor(o.id), inv.id)
            .await
            .expect("renew");
        assert!(link_info(&db.pool, &token).await.is_err(), "old token dead");
        redeem_link(&db.pool, &fresh, Some("ben"), PW)
            .await
            .expect("redeem");
    }

    #[tokio::test]
    async fn reset_link_sets_password_and_signs_out() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let u = create(&db.pool, owner_actor(o.id), new("cleo", Role::Viewer))
            .await
            .expect("cleo");
        let (tok, _) = auth::create_user_session(&db.pool, Some(u.id), 3600, None, None)
            .await
            .expect("s");
        let (owner_tok, _) = auth::create_user_session(&db.pool, Some(o.id), 3600, None, None)
            .await
            .expect("s");
        let (link, _) = create_reset(&db.pool, owner_actor(o.id), u.id)
            .await
            .expect("reset");
        assert_eq!(
            link_info(&db.pool, &link)
                .await
                .expect("i")
                .username
                .as_deref(),
            Some("cleo")
        );
        let (after, kind) = redeem_link(&db.pool, &link, None, "a brand new pw")
            .await
            .expect("redeem");
        assert_eq!(kind, LinkKind::Reset);
        assert!(!after.must_change_password);
        let now = Utc::now().timestamp();
        assert!(!auth::session_valid(&db.pool, &tok, now).await.expect("q"));
        assert!(auth::session_valid(&db.pool, &owner_tok, now)
            .await
            .expect("q"));
        assert!(auth::check_login(&db.pool, "cleo", "a brand new pw")
            .await
            .expect("q"));
    }

    #[tokio::test]
    async fn disabled_and_expired_people_cannot_sign_in() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let mut n = new("dora", Role::Viewer);
        n.expires_at = Some("2020-01-01T00:00:00Z");
        create(&db.pool, owner_actor(o.id), n).await.expect("dora");
        assert_eq!(
            auth::login(&db.pool, "dora", PW).await.expect("q"),
            auth::Login::Inactive
        );
        assert_eq!(
            auth::login(&db.pool, "dora", "wrong password")
                .await
                .expect("q"),
            auth::Login::Bad
        );
    }

    #[tokio::test]
    async fn reset_admin_signs_out_only_the_owner() {
        let (db, _d) = db().await;
        let o = with_owner(&db.pool).await;
        let u = create(&db.pool, owner_actor(o.id), new("eve", Role::Admin))
            .await
            .expect("eve");
        let (eve_tok, _) = auth::create_user_session(&db.pool, Some(u.id), 3600, None, None)
            .await
            .expect("s");
        let (owner_tok, _) = auth::create_user_session(&db.pool, Some(o.id), 3600, None, None)
            .await
            .expect("s");
        auth::reset_admin(&db.pool, "thomas2", "another password")
            .await
            .expect("reset");
        let now = Utc::now().timestamp();
        assert!(auth::session_valid(&db.pool, &eve_tok, now)
            .await
            .expect("q"));
        assert!(!auth::session_valid(&db.pool, &owner_tok, now)
            .await
            .expect("q"));
        assert_eq!(
            owner(&db.pool).await.expect("q").expect("o").username,
            "thomas2"
        );
        // The pre-doc-22 row follows, for downgrades.
        let legacy: String = sqlx::query_scalar("SELECT username FROM admin_user WHERE id = 1")
            .fetch_one(&db.pool)
            .await
            .expect("q");
        assert_eq!(legacy, "thomas2");
        assert!(auth::reset_admin(&db.pool, "eve", "another password")
            .await
            .is_err());
    }
}
