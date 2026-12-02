//! Foreman-native SQLite database handle.
//!
//! Separate from the Spoolman DB (managed by `spoolman-rs`).
//! Path comes from server config.
//!
//! Uses `SqlitePool` directly — no `AnyPool`, typed binds throughout.
//! Migration SQL is embedded as a string constant; tables are created with
//! `IF NOT EXISTS` so the runner is idempotent on every startup.

use std::path::Path;

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
    SqlitePool,
};

use crate::error::AppError;

/// Embedded initial schema (all tables, idempotent via IF NOT EXISTS).
const SCHEMA_SQL: &str = include_str!("../migrations/0001_initial.sql");

/// Incremental migrations applied after the initial schema.
/// Each is a single SQL statement. We catch "duplicate column" errors to make
/// them idempotent (the column already exists in fresh databases).
const MIGRATIONS: &[&str] = &[
    // 0002: TLS fingerprint pinning for Bambu printers.
    "ALTER TABLE printer ADD COLUMN tls_fingerprint TEXT",
    // 0003: Path failover timing settings.
    "ALTER TABLE printer ADD COLUMN fail_after_checks INTEGER NOT NULL DEFAULT 3",
    "ALTER TABLE printer ADD COLUMN return_after_secs  INTEGER NOT NULL DEFAULT 60",
    // 0004: SSH host key presented after a change, awaiting approval.
    "ALTER TABLE printer_ssh ADD COLUMN pending_host_key_fingerprint TEXT",
    // 0005: idle auto-close for SSH connections (seconds, 0 = never).
    "ALTER TABLE printer_ssh ADD COLUMN idle_timeout_secs INTEGER NOT NULL DEFAULT 900",
    // 0006: single admin, server-side sessions, API keys (tokens stored as SHA-256).
    "CREATE TABLE IF NOT EXISTS admin_user (\
       id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1), username TEXT NOT NULL, \
       password_hash TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS auth_session (\
       id INTEGER PRIMARY KEY NOT NULL, token_hash TEXT NOT NULL UNIQUE, \
       created_at TEXT NOT NULL, expires_at INTEGER NOT NULL, ip TEXT, user_agent TEXT)",
    "CREATE TABLE IF NOT EXISTS api_key (\
       id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL, prefix TEXT NOT NULL, \
       key_hash TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL, last_used_at TEXT, \
       revoked_at TEXT)",
    // 0007: Library index + parsed file facts (see migrations/0007_library.sql).
    "CREATE TABLE IF NOT EXISTS library_entry (\
       id INTEGER PRIMARY KEY NOT NULL, path TEXT NOT NULL, parent TEXT NOT NULL, kind TEXT NOT NULL, \
       size INTEGER NOT NULL DEFAULT 0, hash TEXT, mtime INTEGER, added_at TEXT NOT NULL, \
       starred INTEGER NOT NULL DEFAULT 0, deleted_at TEXT, trash_id TEXT, \
       trash_root INTEGER NOT NULL DEFAULT 0)",
    "CREATE UNIQUE INDEX IF NOT EXISTS library_entry_live_path \
       ON library_entry(path) WHERE deleted_at IS NULL",
    "CREATE INDEX IF NOT EXISTS library_entry_parent ON library_entry(parent)",
    "CREATE TABLE IF NOT EXISTS file_meta (\
       entry_id INTEGER PRIMARY KEY NOT NULL REFERENCES library_entry(id) ON DELETE CASCADE, \
       format TEXT NOT NULL, parse_status TEXT NOT NULL, parse_error TEXT, slicer TEXT, \
       slicer_version TEXT, printer_model TEXT, printer_settings_id TEXT, printer_model_id TEXT, \
       nozzle_diameter REAL, print_time_secs INTEGER, \
       layer_count INTEGER, bed_width REAL, bed_depth REAL, filament_settings_id TEXT, \
       suggested_spool_id INTEGER, tools_json TEXT NOT NULL DEFAULT '[]', \
       plates_json TEXT NOT NULL DEFAULT '[]', thumb_file TEXT, parsed_at TEXT NOT NULL)",
    // 0008: slicer profiles per printer + plate-clear + auto-start (3.3 + 3.4).
    "ALTER TABLE printer ADD COLUMN slicer_profiles TEXT NOT NULL DEFAULT '[]'",
    "ALTER TABLE printer ADD COLUMN plate_clear INTEGER NOT NULL DEFAULT 1",
    "ALTER TABLE printer ADD COLUMN auto_start_from_queue INTEGER NOT NULL DEFAULT 1",
    // 0009: printer queues + fleet queue (3.5, see migrations/0009_queue.sql).
    "CREATE TABLE IF NOT EXISTS queue_item (\
       id INTEGER PRIMARY KEY NOT NULL, file_id INTEGER NOT NULL, file_name TEXT NOT NULL, \
       source TEXT NOT NULL DEFAULT 'manual', added_by TEXT NOT NULL, added_at TEXT NOT NULL, \
       status TEXT NOT NULL DEFAULT 'waiting', \
       printer_id INTEGER REFERENCES printer(id) ON DELETE SET NULL, \
       from_fleet INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL DEFAULT 0, \
       error TEXT, updated_at TEXT NOT NULL)",
    "CREATE INDEX IF NOT EXISTS ix_queue_item_status ON queue_item (status)",
    // 0010: job engine (3.6, see migrations/0010_jobs.sql).
    "CREATE TABLE IF NOT EXISTS job (\
       id INTEGER PRIMARY KEY NOT NULL, \
       printer_id INTEGER REFERENCES printer(id) ON DELETE SET NULL, \
       printer_name TEXT NOT NULL, file_id INTEGER, file_name TEXT NOT NULL, \
       queue_item_id INTEGER, started_at TEXT NOT NULL, ended_at TEXT, duration_secs INTEGER, \
       end_state TEXT NOT NULL DEFAULT 'running', outcome TEXT, fail_reason TEXT, error TEXT, \
       usage_reporter TEXT NOT NULL DEFAULT 'foreman', grams_planned REAL, grams_used REAL, \
       grams_deducted REAL NOT NULL DEFAULT 0, material TEXT, \
       tools_json TEXT NOT NULL DEFAULT '[]', deduct_state TEXT NOT NULL DEFAULT 'none', \
       thumb_url TEXT)",
    "CREATE INDEX IF NOT EXISTS ix_job_printer ON job (printer_id)",
    "CREATE INDEX IF NOT EXISTS ix_job_started ON job (started_at)",
    "ALTER TABLE printer ADD COLUMN usage_reporter TEXT NOT NULL DEFAULT 'auto'",
    "ALTER TABLE attention_item ADD COLUMN job_id INTEGER",
    // 0011: tracked filaments (4.3, see migrations/0011_inventory.sql).
    "CREATE TABLE IF NOT EXISTS tracked_filament (\
       filament_id INTEGER PRIMARY KEY NOT NULL, \
       target INTEGER NOT NULL, \
       buy_below INTEGER NOT NULL, \
       updated_at TEXT NOT NULL)",
    // 0012: templates + projects (5.1, see migrations/0012_projects.sql).
    "CREATE TABLE IF NOT EXISTS template (\
       id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL, category TEXT, notes TEXT, \
       thumb_file_id INTEGER, body_json TEXT NOT NULL DEFAULT '{}', \
       created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS project (\
       id INTEGER PRIMARY KEY NOT NULL, name TEXT NOT NULL, \
       template_id INTEGER REFERENCES template(id) ON DELETE SET NULL, template_name TEXT, \
       sets INTEGER NOT NULL DEFAULT 1, due_date TEXT, status TEXT NOT NULL DEFAULT 'active', \
       created_at TEXT NOT NULL, closed_at TEXT)",
    "CREATE TABLE IF NOT EXISTS project_slot (\
       id INTEGER PRIMARY KEY NOT NULL, \
       project_id INTEGER NOT NULL REFERENCES project(id) ON DELETE CASCADE, \
       key TEXT NOT NULL, label TEXT, hex TEXT, spool_id INTEGER, position INTEGER NOT NULL DEFAULT 0)",
    "CREATE TABLE IF NOT EXISTS project_plate (\
       id INTEGER PRIMARY KEY NOT NULL, \
       project_id INTEGER NOT NULL REFERENCES project(id) ON DELETE CASCADE, \
       name TEXT NOT NULL, file_id INTEGER NOT NULL, copies INTEGER NOT NULL DEFAULT 1, \
       printed INTEGER NOT NULL DEFAULT 0, tools_json TEXT NOT NULL DEFAULT '[]', \
       position INTEGER NOT NULL DEFAULT 0)",
    "CREATE TABLE IF NOT EXISTS project_event (\
       id INTEGER PRIMARY KEY NOT NULL, \
       project_id INTEGER NOT NULL REFERENCES project(id) ON DELETE CASCADE, \
       at TEXT NOT NULL, text TEXT NOT NULL)",
    "ALTER TABLE queue_item ADD COLUMN project_plate_id INTEGER",
    "ALTER TABLE job ADD COLUMN project_plate_id INTEGER",
    // 0013: filament slots per file (5.2, see migrations/0013_slots.sql).
    "ALTER TABLE file_meta ADD COLUMN slot_kind TEXT",
    "ALTER TABLE file_meta ADD COLUMN slots_json TEXT",
    // 0014: maintenance tasks + service log (5.3, see migrations/0014_maintenance.sql).
    "CREATE TABLE IF NOT EXISTS maintenance_task (\
       id INTEGER PRIMARY KEY NOT NULL, \
       printer_id INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE, \
       name TEXT NOT NULL, notes TEXT, basis TEXT NOT NULL, interval REAL NOT NULL, \
       every_days INTEGER, snooze REAL NOT NULL DEFAULT 0, since TEXT, \
       created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "CREATE INDEX IF NOT EXISTS ix_maintenance_task_printer ON maintenance_task (printer_id)",
    "CREATE TABLE IF NOT EXISTS maintenance_log (\
       id INTEGER PRIMARY KEY NOT NULL, \
       task_id INTEGER REFERENCES maintenance_task(id) ON DELETE SET NULL, \
       printer_id INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE, \
       task_name TEXT NOT NULL, basis TEXT NOT NULL, interval REAL NOT NULL, \
       counter REAL NOT NULL, days REAL NOT NULL, done_at TEXT NOT NULL, done_by TEXT NOT NULL, \
       notes TEXT, prev_since TEXT, prev_snooze REAL NOT NULL DEFAULT 0)",
    "CREATE INDEX IF NOT EXISTS ix_maintenance_log_task ON maintenance_log (task_id)",
    "CREATE INDEX IF NOT EXISTS ix_maintenance_log_printer ON maintenance_log (printer_id)",
    // 0015: open Attention items unique per (printer, kind) (session 32, see
    // migrations/0015_attention_unique.sql). Clear duplicates (keep the oldest
    // open one), then enforce it.
    "UPDATE attention_item SET cleared_at = COALESCE(cleared_at, created_at) \
     WHERE cleared_at IS NULL AND id NOT IN (\
       SELECT MIN(id) FROM attention_item WHERE cleared_at IS NULL \
       GROUP BY COALESCE(printer_id, -1), kind)",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_attention_item_open \
     ON attention_item (COALESCE(printer_id, -1), kind) WHERE cleared_at IS NULL",
    // 0016: calibration history (5.4, see migrations/0016_calibration.sql).
    "CREATE TABLE IF NOT EXISTS skew_calibration (\
       id INTEGER PRIMARY KEY NOT NULL, \
       printer_id INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE, \
       planes_json TEXT NOT NULL, measured_at TEXT NOT NULL, measured_by TEXT NOT NULL, \
       applied_at TEXT, applied_by TEXT, notes TEXT)",
    "CREATE INDEX IF NOT EXISTS ix_skew_calibration_printer ON skew_calibration (printer_id)",
    "CREATE TABLE IF NOT EXISTS shrinkage_calibration (\
       id INTEGER PRIMARY KEY NOT NULL, filament_id INTEGER NOT NULL, \
       filament_name TEXT NOT NULL, \
       printer_id INTEGER REFERENCES printer(id) ON DELETE SET NULL, printer_name TEXT, \
       printer_skew_corrected INTEGER NOT NULL DEFAULT 0, input_json TEXT NOT NULL, \
       shrinkage_xy REAL, shrinkage_z REAL, saved_at TEXT NOT NULL, saved_by TEXT NOT NULL)",
    "CREATE INDEX IF NOT EXISTS ix_shrinkage_calibration_filament \
     ON shrinkage_calibration (filament_id)",
    // 0017: MCP access per API key (6.5, see migrations/0017_mcp.sql).
    "CREATE TABLE IF NOT EXISTS mcp_key_policy (\
       api_key_id INTEGER PRIMARY KEY NOT NULL REFERENCES api_key(id) ON DELETE CASCADE, \
       tools_json TEXT, allow_destructive INTEGER NOT NULL DEFAULT 0, \
       rate_per_minute INTEGER NOT NULL DEFAULT 60, updated_at TEXT NOT NULL)",
    // 0018: one open job per printer (see migrations/0018_job_open_unique.sql). Keep
    // the oldest running job per printer, close the rest, then enforce it.
    "UPDATE job SET end_state = 'error', ended_at = COALESCE(ended_at, started_at), \
     error = 'duplicate job opened by a start race (merged by migration 0018)', \
     deduct_state = 'skipped' \
     WHERE end_state = 'running' AND printer_id IS NOT NULL \
     AND id NOT IN (SELECT MIN(id) FROM job WHERE end_state = 'running' GROUP BY printer_id)",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_job_open_printer \
     ON job (printer_id) WHERE end_state = 'running'",
    // 0019: Bambu Cloud accounts (doc 07 §B, see migrations/0019_bambu_account.sql).
    "CREATE TABLE IF NOT EXISTS bambu_account (\
       id INTEGER PRIMARY KEY NOT NULL, label TEXT NOT NULL, \
       region TEXT NOT NULL CHECK (region IN ('global', 'china')), email TEXT NOT NULL, \
       token TEXT, token_expires_at TEXT, last_ok_at TEXT, last_error TEXT, \
       created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "ALTER TABLE printer ADD COLUMN bambu_account_id INTEGER \
     REFERENCES bambu_account(id) ON DELETE SET NULL",
    // 0020: Bambu Cloud transport (doc 07 §B session 3, see migrations/0020_bambu_token_rejected.sql).
    // Set when Bambu refuses the stored token; nothing retries until it is replaced.
    "ALTER TABLE bambu_account ADD COLUMN token_rejected_at TEXT",
    // 0021: the filament a swatch print is for (see migrations/0021_swatch_job.sql).
    // Already present on databases that ran the pre-rebase 0018: "duplicate column" is skipped.
    "ALTER TABLE job ADD COLUMN swatch_filament_id INTEGER",
];

/// Schema level of this build: one step per [`MIGRATIONS`] statement (they are only
/// ever appended). Written to `PRAGMA user_version` on connect, so a backup can tell
/// whether its `foreman.db` came from a newer Foreman.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32 + 1;

/// Read `PRAGMA user_version` (0 for databases from before session 35).
pub async fn schema_version(pool: &SqlitePool) -> Result<u32, AppError> {
    let v: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(u32::try_from(v).unwrap_or(0))
}

/// Foreman-native database handle.
#[derive(Debug, Clone)]
pub struct ForemanDb {
    pub pool: SqlitePool,
}

impl ForemanDb {
    /// Open (or create) the Foreman SQLite database at `path` and apply the
    /// embedded schema (idempotent — `CREATE TABLE IF NOT EXISTS`).
    pub async fn connect(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::Database(format!("create data dir: {e}")))?;
        }

        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);

        let pool = SqlitePool::connect_with(opts)
            .await
            .map_err(|e| AppError::Database(format!("open db: {e}")))?;

        Self::run_schema(&pool).await?;
        Self::run_migrations(&pool).await?;
        if schema_version(&pool).await? < SCHEMA_VERSION {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "PRAGMA user_version = {SCHEMA_VERSION}"
            )))
            .execute(&pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        Ok(ForemanDb { pool })
    }

    /// Apply incremental migrations, ignoring "duplicate column" errors
    /// so they are idempotent across fresh and existing databases.
    async fn run_migrations(pool: &SqlitePool) -> Result<(), AppError> {
        for stmt in MIGRATIONS {
            match sqlx::query(*stmt).execute(pool).await {
                Ok(_) => {}
                Err(e) => {
                    let msg = e.to_string();
                    if msg.contains("duplicate column") {
                        continue;
                    }
                    return Err(AppError::Database(format!("migration: {e}\nSQL: {stmt}")));
                }
            }
        }
        Ok(())
    }

    /// Execute the embedded schema SQL, skipping blank lines and comments.
    async fn run_schema(pool: &SqlitePool) -> Result<(), AppError> {
        for stmt in SCHEMA_SQL.split(';') {
            let stmt = stmt.trim();
            // Skip empty chunks and comment-only blocks.
            let non_comment: String = stmt
                .lines()
                .filter(|l| !l.trim_start().starts_with("--") && !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if non_comment.is_empty() {
                continue;
            }
            sqlx::query(stmt)
                .execute(pool)
                .await
                .map_err(|e| AppError::Database(format!("schema: {e}\nSQL: {stmt}")))?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A database from before 0018 holds two open jobs on one printer: reconnecting
    /// keeps the oldest, closes the other without deduction, and enforces the index.
    #[tokio::test]
    async fn migration_0018_merges_duplicate_open_jobs() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::connect(&path).await.expect("connect");
        sqlx::query("DROP INDEX ux_job_open_printer")
            .execute(&db.pool)
            .await
            .expect("drop index");
        for id in [1, 2] {
            sqlx::query(
                "INSERT INTO printer (id, name, firmware, tags, sort_order, created_at, updated_at) \
                 VALUES (?, 'P', 'moonraker', '[]', 0, 'x', 'x')",
            )
            .bind(id)
            .execute(&db.pool)
            .await
            .expect("printer");
        }
        for (id, printer) in [(1, 1), (2, 1), (3, 2)] {
            sqlx::query(
                "INSERT INTO job (id, printer_id, printer_name, file_name, started_at) \
                 VALUES (?, ?, 'P', 'f', '2026-01-01T00:00:00Z')",
            )
            .bind(id)
            .bind(printer)
            .execute(&db.pool)
            .await
            .expect("job");
        }
        db.pool.close().await;
        let db = ForemanDb::connect(&path).await.expect("reconnect");
        let rows: Vec<(i64, String, String)> =
            sqlx::query_as("SELECT id, end_state, deduct_state FROM job ORDER BY id")
                .fetch_all(&db.pool)
                .await
                .expect("rows");
        assert_eq!(
            rows,
            vec![
                (1, "running".into(), "none".into()),
                (2, "error".into(), "skipped".into()),
                (3, "running".into(), "none".into()),
            ]
        );
        let dup = sqlx::query(
            "INSERT INTO job (printer_id, printer_name, file_name, started_at) \
             VALUES (1, 'P', 'f', 'now')",
        )
        .execute(&db.pool)
        .await;
        assert!(dup.is_err(), "index enforced after the merge");
    }

    async fn open_fresh() -> (ForemanDb, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let db = ForemanDb::connect(&dir.path().join("foreman.db"))
            .await
            .expect("connect");
        (db, dir)
    }

    #[tokio::test]
    async fn fresh_db_creates_all_tables() {
        let (db, _dir) = open_fresh().await;

        for table in &[
            "printer",
            "printer_path",
            "printer_ssh",
            "webcam",
            "macro_favourite",
            "temp_preset",
            "shell_macro",
            "audit_log",
            "attention_item",
            "setting",
        ] {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?",
            )
            .bind(*table)
            .fetch_one(&db.pool)
            .await
            .unwrap_or(0);

            assert!(count > 0, "table '{table}' missing from fresh schema");
        }
    }

    #[tokio::test]
    async fn schema_is_idempotent() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");

        let _db1 = ForemanDb::connect(&path).await.expect("first open");
        let _db2 = ForemanDb::connect(&path).await.expect("second open");
    }

    async fn swatch_columns(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('job') WHERE name = 'swatch_filament_id'",
        )
        .fetch_one(pool)
        .await
        .expect("table_info")
    }

    /// A database that ran the swatch migration as 0018 on its branch (column
    /// present, `user_version` 50) migrates through 0021 without error, keeps its
    /// data, and ends at this build's version: past 50, so nothing reads it as newer
    /// and later migrations still run.
    #[tokio::test]
    async fn migration_0021_on_a_db_that_already_has_the_column() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::connect(&path).await.expect("connect");
        sqlx::query(
            "INSERT INTO job (id, printer_name, file_name, started_at, swatch_filament_id) \
             VALUES (1, 'P', 'swatch-fil12-x.gcode', '2026-01-01T00:00:00Z', 12)",
        )
        .execute(&db.pool)
        .await
        .expect("job");
        sqlx::query("PRAGMA user_version = 50")
            .execute(&db.pool)
            .await
            .expect("set version");
        db.pool.close().await;

        let db = ForemanDb::connect(&path).await.expect("reconnect");
        assert_eq!(swatch_columns(&db.pool).await, 1);
        let kept: Option<i64> = sqlx::query_scalar("SELECT swatch_filament_id FROM job")
            .fetch_one(&db.pool)
            .await
            .expect("row");
        assert_eq!(kept, Some(12));
        let v = schema_version(&db.pool).await.expect("version");
        assert_eq!(v, SCHEMA_VERSION);
        assert!(v > 50, "must move past the branch build's 50");
    }
}
