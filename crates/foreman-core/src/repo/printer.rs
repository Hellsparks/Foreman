//! Repository functions for the `printer` table.
//!
//! Uses the sqlx runtime query API (`sqlx::query()` / `sqlx::query_as()`).
//! No `query!()` macro — no DATABASE_URL required at compile time.

use chrono::Utc;
use sqlx::{FromRow, SqlitePool};

use crate::{
    domain::{CreatePrinter, FirmwareKind, MarlinSettings, Printer, UpdatePrinter, UsageReporter},
    error::AppError,
};

// ---------------------------------------------------------------------------
// Row type (maps directly onto the SQL columns)
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct PrinterRow {
    id: i64,
    name: String,
    firmware: String,
    primary_url: Option<String>,
    api_key: Option<String>,
    serial_number: Option<String>,
    access_code: Option<String>,
    username: Option<String>,
    camera_url: Option<String>,
    marlin_settings: Option<String>,
    connect_linked: i64,
    tls_fingerprint: Option<String>,
    tags: String,
    hardened_nozzle: i64,
    slicer_profiles: String,
    sort_order: i64,
    fail_after_checks: i64,
    return_after_secs: i64,
    plate_clear: i64,
    auto_start_from_queue: i64,
    usage_reporter: String,
    bambu_account_id: Option<i64>,
    bambu_firmware: Option<String>,
    lan_developer_mode: i64,
    created_at: String,
    updated_at: String,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn parse_firmware(s: &str) -> Result<FirmwareKind, AppError> {
    match s {
        "moonraker" => Ok(FirmwareKind::Moonraker),
        "octoprint" => Ok(FirmwareKind::Octoprint),
        "bambu" => Ok(FirmwareKind::Bambu),
        "duet" => Ok(FirmwareKind::Duet),
        "prusalink" => Ok(FirmwareKind::Prusalink),
        "marlin_tcp" => Ok(FirmwareKind::MarlinTcp),
        other => Err(AppError::Database(format!(
            "unknown firmware kind: {other}"
        ))),
    }
}

fn firmware_str(k: &FirmwareKind) -> &'static str {
    match k {
        FirmwareKind::Moonraker => "moonraker",
        FirmwareKind::Octoprint => "octoprint",
        FirmwareKind::Bambu => "bambu",
        FirmwareKind::Duet => "duet",
        FirmwareKind::Prusalink => "prusalink",
        FirmwareKind::MarlinTcp => "marlin_tcp",
    }
}

fn parse_marlin(json: Option<&str>) -> Option<MarlinSettings> {
    serde_json::from_str(json?).ok()
}

fn marlin_json(s: Option<&MarlinSettings>) -> Option<String> {
    s.and_then(|s| serde_json::to_string(s).ok())
}

/// Marlin settings must make sense before they are stored.
fn check_marlin(s: Option<&MarlinSettings>) -> Result<(), AppError> {
    match s.and_then(MarlinSettings::problem) {
        Some(p) => Err(AppError::InvalidInput(format!("Marlin settings: {p}"))),
        None => Ok(()),
    }
}

/// A Marlin board over TCP takes one client: a second connection drops the first.
/// Two Foreman printers on one address would knock each other offline every
/// reconnect, so an address can belong to one Marlin printer only.
async fn check_marlin_address(
    pool: &SqlitePool,
    firmware: &str,
    url: Option<&str>,
    except_id: Option<i64>,
) -> Result<(), AppError> {
    if firmware != "marlin_tcp" {
        return Ok(());
    }
    let Some(want) = url.and_then(crate::drivers::marlin::parse_addr) else {
        return Ok(());
    };
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, name, primary_url FROM printer WHERE firmware = 'marlin_tcp' AND id != ?",
    )
    .bind(except_id.unwrap_or(-1))
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    let same = |u: &str| {
        crate::drivers::marlin::parse_addr(u)
            .is_some_and(|(h, p)| p == want.1 && h.eq_ignore_ascii_case(&want.0))
    };
    match rows.iter().find(|(_, _, u)| u.as_deref().is_some_and(same)) {
        Some((_, name, _)) => Err(AppError::InvalidInput(format!(
            "{}:{} is already added as \"{name}\": a Marlin printer takes one connection, so it can be added once",
            want.0, want.1
        ))),
        None => Ok(()),
    }
}

/// A camera URL as stored: trimmed, blank = none.
fn clean_camera(url: Option<&str>) -> Option<String> {
    url.map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
}

fn parse_tags(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn tags_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_owned())
}

fn parse_dt(s: &str) -> chrono::DateTime<Utc> {
    s.parse().unwrap_or_else(|_| Utc::now())
}

impl PrinterRow {
    fn into_domain(self) -> Result<Printer, AppError> {
        Ok(Printer {
            id: self.id,
            name: self.name,
            firmware: parse_firmware(&self.firmware)?,
            primary_url: self.primary_url,
            api_key: self.api_key,
            serial_number: self.serial_number,
            access_code: self.access_code,
            username: self.username,
            marlin: parse_marlin(self.marlin_settings.as_deref()),
            camera_url: self.camera_url,
            connect_linked: self.connect_linked != 0,
            tls_fingerprint: self.tls_fingerprint,
            tags: parse_tags(&self.tags),
            hardened_nozzle: self.hardened_nozzle != 0,
            slicer_profiles: parse_tags(&self.slicer_profiles),
            sort_order: self.sort_order,
            fail_after_checks: self.fail_after_checks,
            return_after_secs: self.return_after_secs,
            plate_clear: self.plate_clear != 0,
            auto_start_from_queue: self.auto_start_from_queue != 0,
            usage_reporter: UsageReporter::parse(&self.usage_reporter),
            bambu_account_id: self.bambu_account_id,
            bambu_firmware: self.bambu_firmware,
            lan_developer_mode: self.lan_developer_mode != 0,
            created_at: parse_dt(&self.created_at),
            updated_at: parse_dt(&self.updated_at),
        })
    }
}

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

const SQL_LIST: &str =
    "SELECT id, name, firmware, primary_url, api_key, serial_number, access_code, username, camera_url, \
     marlin_settings, (connect_token_hash IS NOT NULL) AS connect_linked, \
     tls_fingerprint, tags, hardened_nozzle, slicer_profiles, sort_order, \
     fail_after_checks, return_after_secs, plate_clear, auto_start_from_queue, \
     usage_reporter, bambu_account_id, bambu_firmware, lan_developer_mode, created_at, updated_at \
     FROM printer ORDER BY sort_order ASC, id ASC";

const SQL_GET: &str =
    "SELECT id, name, firmware, primary_url, api_key, serial_number, access_code, username, camera_url, \
     marlin_settings, (connect_token_hash IS NOT NULL) AS connect_linked, \
     tls_fingerprint, tags, hardened_nozzle, slicer_profiles, sort_order, \
     fail_after_checks, return_after_secs, plate_clear, auto_start_from_queue, \
     usage_reporter, bambu_account_id, bambu_firmware, lan_developer_mode, created_at, updated_at \
     FROM printer WHERE id=?";

/// Return all printers ordered by `sort_order`, then `id`.
pub async fn list(pool: &SqlitePool) -> Result<Vec<Printer>, AppError> {
    let rows: Vec<PrinterRow> = sqlx::query_as(SQL_LIST)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

    rows.into_iter().map(|r| r.into_domain()).collect()
}

/// Return a single printer by id.
pub async fn get(pool: &SqlitePool, id: i64) -> Result<Printer, AppError> {
    let row: Option<PrinterRow> = sqlx::query_as(SQL_GET)
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

    row.ok_or_else(|| AppError::NotFound(format!("printer {id}")))
        .and_then(|r| r.into_domain())
}

/// Insert a new printer and return the created record.
pub async fn create(pool: &SqlitePool, req: CreatePrinter) -> Result<Printer, AppError> {
    let now = Utc::now().to_rfc3339();
    let firmware = firmware_str(&req.firmware).to_owned();
    let tags = tags_json(&req.tags);
    let hardened: i64 = req.hardened_nozzle as i64;
    let slicer_profiles = tags_json(&req.slicer_profiles);
    let sort_order = req.sort_order.unwrap_or(0);
    let fail_after_checks = req.fail_after_checks.unwrap_or(3);
    let return_after_secs = req.return_after_secs.unwrap_or(60);
    check_marlin(req.marlin.as_ref())?;
    check_marlin_address(pool, &firmware, req.primary_url.as_deref(), None).await?;

    let id = sqlx::query(
        "INSERT INTO printer \
         (name, firmware, primary_url, api_key, serial_number, access_code, username, \
          camera_url, marlin_settings, tags, hardened_nozzle, slicer_profiles, sort_order, \
          fail_after_checks, return_after_secs, \
          created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&req.name)
    .bind(&firmware)
    .bind(&req.primary_url)
    .bind(&req.api_key)
    .bind(&req.serial_number)
    .bind(&req.access_code)
    .bind(&req.username)
    .bind(clean_camera(req.camera_url.as_deref()))
    .bind(marlin_json(req.marlin.as_ref()))
    .bind(&tags)
    .bind(hardened)
    .bind(&slicer_profiles)
    .bind(sort_order)
    .bind(fail_after_checks)
    .bind(return_after_secs)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?
    .last_insert_rowid();

    get(pool, id).await
}

/// Update fields on an existing printer.  `None` fields are left unchanged.
pub async fn update(pool: &SqlitePool, id: i64, req: UpdatePrinter) -> Result<Printer, AppError> {
    let current = get(pool, id).await?;
    // Only a changed address or type is checked: other edits never fail on it.
    let addr_changed = req.primary_url.is_some() || req.firmware.is_some();

    let name = req.name.unwrap_or(current.name);
    let firmware = firmware_str(&req.firmware.unwrap_or(current.firmware)).to_owned();
    let primary_url = req.primary_url.or(current.primary_url);
    let api_key = req.api_key.or(current.api_key);
    let serial_number = req.serial_number.or(current.serial_number);
    // A masked password sent back unchanged keeps the stored one.
    let access_code = req
        .access_code
        .filter(|c| !crate::domain::is_masked(c))
        .or(current.access_code);
    let username = req.username.or(current.username);
    // `""` removes the camera; `None` keeps it.
    let camera_url = match req.camera_url.as_deref() {
        Some(u) => clean_camera(Some(u))
            .map(|u| crate::domain::restore_url_password(&u, current.camera_url.as_deref())),
        None => current.camera_url,
    };
    check_marlin(req.marlin.as_ref())?;
    if addr_changed {
        check_marlin_address(pool, &firmware, primary_url.as_deref(), Some(id)).await?;
    }
    let marlin = marlin_json(req.marlin.or(current.marlin).as_ref());
    let tags = tags_json(&req.tags.unwrap_or(current.tags));
    let hardened: i64 = req.hardened_nozzle.unwrap_or(current.hardened_nozzle) as i64;
    let slicer_profiles = tags_json(&req.slicer_profiles.unwrap_or(current.slicer_profiles));
    let sort_order = req.sort_order.unwrap_or(current.sort_order);
    let fail_after_checks = req.fail_after_checks.unwrap_or(current.fail_after_checks);
    let return_after_secs = req.return_after_secs.unwrap_or(current.return_after_secs);
    let plate_clear: i64 = req.plate_clear.unwrap_or(current.plate_clear) as i64;
    let auto_start: i64 = req
        .auto_start_from_queue
        .unwrap_or(current.auto_start_from_queue) as i64;
    let usage_reporter = req
        .usage_reporter
        .unwrap_or(current.usage_reporter)
        .as_str();
    let developer_mode: i64 = req.lan_developer_mode.unwrap_or(current.lan_developer_mode) as i64;
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE printer \
         SET name=?, firmware=?, primary_url=?, api_key=?, serial_number=?, \
             access_code=?, username=?, camera_url=?, marlin_settings=?, tags=?, hardened_nozzle=?, \
             slicer_profiles=?, sort_order=?, fail_after_checks=?, return_after_secs=?, \
             plate_clear=?, auto_start_from_queue=?, usage_reporter=?, lan_developer_mode=?, \
             updated_at=? \
         WHERE id=?",
    )
    .bind(&name)
    .bind(&firmware)
    .bind(&primary_url)
    .bind(&api_key)
    .bind(&serial_number)
    .bind(&access_code)
    .bind(&username)
    .bind(&camera_url)
    .bind(&marlin)
    .bind(&tags)
    .bind(hardened)
    .bind(&slicer_profiles)
    .bind(sort_order)
    .bind(fail_after_checks)
    .bind(return_after_secs)
    .bind(plate_clear)
    .bind(auto_start)
    .bind(usage_reporter)
    .bind(developer_mode)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;

    get(pool, id).await
}

/// Remember the firmware version a Bambu printer reported. Returns whether it changed.
pub async fn set_bambu_firmware(
    pool: &SqlitePool,
    id: i64,
    version: &str,
) -> Result<bool, AppError> {
    let done = sqlx::query(
        "UPDATE printer SET bambu_firmware=?, updated_at=? \
         WHERE id=? AND bambu_firmware IS NOT ?",
    )
    .bind(version)
    .bind(Utc::now().to_rfc3339())
    .bind(id)
    .bind(version)
    .execute(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(done.rows_affected() > 0)
}

/// Store the TLS certificate fingerprint for a printer (TOFU pinning).
pub async fn update_tls_fingerprint(
    pool: &SqlitePool,
    id: i64,
    fingerprint: &str,
) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE printer SET tls_fingerprint=?, updated_at=? WHERE id=?")
        .bind(fingerprint)
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// Clear the TLS certificate fingerprint (re-TOFU on next connect).
pub async fn clear_tls_fingerprint(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE printer SET tls_fingerprint=NULL, updated_at=? WHERE id=?")
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// Link the printer to a Bambu Cloud account (its cloud path), or unlink with `None`.
pub async fn set_bambu_account(
    pool: &SqlitePool,
    id: i64,
    account_id: Option<i64>,
) -> Result<(), AppError> {
    let done = sqlx::query("UPDATE printer SET bambu_account_id=?, updated_at=? WHERE id=?")
        .bind(account_id)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("printer {id}")));
    }
    Ok(())
}

/// Set the plate_clear flag on a printer (used by attention actions and the scheduler).
pub async fn set_plate_clear(pool: &SqlitePool, id: i64, clear: bool) -> Result<(), AppError> {
    let now = Utc::now().to_rfc3339();
    let val: i64 = clear as i64;
    sqlx::query("UPDATE printer SET plate_clear=?, updated_at=? WHERE id=?")
        .bind(val)
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Foreman Connect token (stored as its SHA-256)
// ---------------------------------------------------------------------------

/// Give the printer a new Connect token (replacing any earlier one) or, with
/// `None`, unlink it. Only PrusaLink printers speak Connect.
pub async fn set_connect_token(
    pool: &SqlitePool,
    id: i64,
    token: Option<&str>,
) -> Result<(), AppError> {
    let p = get(pool, id).await?;
    if token.is_some() && p.firmware != FirmwareKind::Prusalink {
        return Err(AppError::InvalidInput(
            "Foreman Connect is for Prusa printers (PrusaLink) only".into(),
        ));
    }
    sqlx::query("UPDATE printer SET connect_token_hash=?, updated_at=? WHERE id=?")
        .bind(token.map(crate::auth::token_hash))
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// The printer whose Connect token this is.
pub async fn by_connect_token(pool: &SqlitePool, token: &str) -> Result<Option<i64>, AppError> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(None);
    }
    sqlx::query_scalar("SELECT id FROM printer WHERE connect_token_hash=?")
        .bind(crate::auth::token_hash(token))
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))
}

/// The printer has a Connect token.
pub async fn has_connect_token(pool: &SqlitePool, id: i64) -> Result<bool, AppError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM printer WHERE id=? AND connect_token_hash IS NOT NULL",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(n > 0)
}

/// Delete a printer (and its cascading children).
pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    let affected = sqlx::query("DELETE FROM printer WHERE id=?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?
        .rows_affected();

    if affected == 0 {
        Err(AppError::NotFound(format!("printer {id}")))
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ForemanDb;
    use tempfile::TempDir;

    async fn db() -> (ForemanDb, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let db = ForemanDb::connect(&dir.path().join("foreman.db"))
            .await
            .expect("connect");
        (db, dir)
    }

    fn sample_create() -> CreatePrinter {
        CreatePrinter {
            name: "HellV0".to_owned(),
            firmware: FirmwareKind::Moonraker,
            primary_url: Some("http://10.0.0.177".to_owned()),
            api_key: None,
            serial_number: None,
            access_code: None,
            username: None,
            marlin: None,
            camera_url: None,
            tags: vec!["klipper".to_owned()],
            hardened_nozzle: false,
            slicer_profiles: vec![],
            sort_order: Some(0),
            fail_after_checks: None,
            return_after_secs: None,
        }
    }

    #[tokio::test]
    async fn create_and_get() {
        let (db, _dir) = db().await;
        let p = create(&db.pool, sample_create()).await.expect("create");
        assert_eq!(p.name, "HellV0");
        assert_eq!(p.firmware, FirmwareKind::Moonraker);
        assert_eq!(p.tags, vec!["klipper"]);
        assert!(!p.hardened_nozzle);

        let fetched = get(&db.pool, p.id).await.expect("get");
        assert_eq!(fetched.id, p.id);
        assert_eq!(fetched.name, "HellV0");
    }

    /// A Marlin address can belong to one printer: a second connection would knock
    /// the first offline. Other printers and unrelated edits are unaffected.
    #[tokio::test]
    async fn connect_token_stored_as_hash() {
        let (db, _dir) = db().await;
        let prusa = create(
            &db.pool,
            CreatePrinter {
                firmware: FirmwareKind::Prusalink,
                primary_url: Some("http://10.0.0.11:8095".into()),
                ..sample_create()
            },
        )
        .await
        .expect("prusa");
        let klipper = create(&db.pool, sample_create()).await.expect("klipper");
        assert!(set_connect_token(&db.pool, klipper.id, Some("t"))
            .await
            .is_err());
        assert!(!has_connect_token(&db.pool, prusa.id).await.expect("has"));
        set_connect_token(&db.pool, prusa.id, Some("Tok123"))
            .await
            .expect("set");
        assert!(has_connect_token(&db.pool, prusa.id).await.expect("has"));
        let raw: Option<String> =
            sqlx::query_scalar("SELECT connect_token_hash FROM printer WHERE id=?")
                .bind(prusa.id)
                .fetch_one(&db.pool)
                .await
                .expect("raw");
        assert_ne!(raw.as_deref(), Some("Tok123"), "not stored in plain text");
        assert_eq!(
            by_connect_token(&db.pool, "Tok123").await.expect("by"),
            Some(prusa.id)
        );
        assert_eq!(by_connect_token(&db.pool, "other").await.expect("by"), None);
        assert_eq!(by_connect_token(&db.pool, " ").await.expect("by"), None);
        set_connect_token(&db.pool, prusa.id, None)
            .await
            .expect("unlink");
        assert_eq!(
            by_connect_token(&db.pool, "Tok123").await.expect("by"),
            None
        );
    }

    #[tokio::test]
    async fn marlin_address_only_once() {
        let (db, _dir) = db().await;
        let marlin = |name: &str, url: &str| CreatePrinter {
            name: name.to_owned(),
            firmware: FirmwareKind::MarlinTcp,
            primary_url: Some(url.to_owned()),
            ..sample_create()
        };
        let a = create(&db.pool, marlin("A", "10.0.0.11:8099"))
            .await
            .expect("a");
        let err = create(&db.pool, marlin("B", "tcp://10.0.0.11:8099"))
            .await
            .expect_err("same address");
        assert!(err.to_string().contains("already added as \"A\""), "{err}");
        let b = create(&db.pool, marlin("B", "10.0.0.11:8100"))
            .await
            .expect("other port");
        create(&db.pool, sample_create()).await.expect("klipper");
        let upd = |v: serde_json::Value| serde_json::from_value::<UpdatePrinter>(v).expect("upd");
        assert!(update(
            &db.pool,
            b.id,
            upd(serde_json::json!({"primary_url": "10.0.0.11:8099"}))
        )
        .await
        .is_err());
        update(
            &db.pool,
            a.id,
            upd(serde_json::json!({"primary_url": "10.0.0.11:8099", "name": "A2"})),
        )
        .await
        .expect("own address");
    }

    #[tokio::test]
    async fn list_returns_all() {
        let (db, _dir) = db().await;
        create(&db.pool, sample_create()).await.expect("create 1");
        let mut second = sample_create();
        second.name = "BambuA1".to_owned();
        second.firmware = FirmwareKind::Bambu;
        create(&db.pool, second).await.expect("create 2");

        let printers = list(&db.pool).await.expect("list");
        assert_eq!(printers.len(), 2);
    }

    #[tokio::test]
    async fn update_name_and_tags() {
        let (db, _dir) = db().await;
        let p = create(&db.pool, sample_create()).await.expect("create");

        let updated = update(
            &db.pool,
            p.id,
            UpdatePrinter {
                name: Some("HellV0-renamed".to_owned()),
                tags: Some(vec!["klipper".to_owned(), "voron".to_owned()]),
                firmware: None,
                primary_url: None,
                api_key: None,
                serial_number: None,
                access_code: None,
                username: None,
                marlin: None,
                camera_url: None,
                hardened_nozzle: None,
                slicer_profiles: None,
                sort_order: None,
                fail_after_checks: None,
                return_after_secs: None,
                plate_clear: None,
                auto_start_from_queue: None,
                usage_reporter: None,
                lan_developer_mode: None,
            },
        )
        .await
        .expect("update");

        assert_eq!(updated.name, "HellV0-renamed");
        assert_eq!(updated.tags, vec!["klipper", "voron"]);
        assert_eq!(updated.firmware, FirmwareKind::Moonraker);
    }

    /// A PrusaLink password: stored as typed, answered masked, a masked value sent
    /// back keeps it, a new one replaces it.
    #[tokio::test]
    async fn prusalink_password_masked_and_kept() {
        let (db, _dir) = db().await;
        let mut c = sample_create();
        c.firmware = FirmwareKind::Prusalink;
        c.access_code = Some("nRdCsecret9x".into());
        c.username = Some("maker".into());
        let p = create(&db.pool, c).await.expect("create");
        assert_eq!(p.clone().redacted().access_code.as_deref(), Some("••••9x"));
        let set = |code: &str| UpdatePrinter {
            name: None,
            tags: None,
            firmware: None,
            primary_url: None,
            api_key: None,
            serial_number: None,
            access_code: Some(code.to_owned()),
            username: None,
            marlin: None,
            camera_url: None,
            hardened_nozzle: None,
            slicer_profiles: None,
            sort_order: None,
            fail_after_checks: None,
            return_after_secs: None,
            plate_clear: None,
            auto_start_from_queue: None,
            usage_reporter: None,
            lan_developer_mode: None,
        };
        let kept = update(&db.pool, p.id, set("••••9x")).await.expect("update");
        assert_eq!(kept.access_code.as_deref(), Some("nRdCsecret9x"));
        let new = update(&db.pool, p.id, set("another-one"))
            .await
            .expect("update");
        assert_eq!(new.access_code.as_deref(), Some("another-one"));
        // A Bambu access code is not masked (it is on the printer's screen).
        let mut b = sample_create();
        b.firmware = FirmwareKind::Bambu;
        b.access_code = Some("12345678".into());
        let b = create(&db.pool, b).await.expect("create");
        assert_eq!(b.redacted().access_code.as_deref(), Some("12345678"));
    }

    #[tokio::test]
    async fn delete_removes_printer() {
        let (db, _dir) = db().await;
        let p = create(&db.pool, sample_create()).await.expect("create");
        delete(&db.pool, p.id).await.expect("delete");

        let err = get(&db.pool, p.id).await;
        assert!(matches!(err, Err(AppError::NotFound(_))));
    }

    #[tokio::test]
    async fn get_missing_returns_not_found() {
        let (db, _dir) = db().await;
        let err = get(&db.pool, 9999).await;
        assert!(matches!(err, Err(AppError::NotFound(_))));
    }
}
