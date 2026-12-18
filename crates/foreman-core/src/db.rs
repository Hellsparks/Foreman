//! Foreman-native SQLite database handle.
//!
//! Separate from the Spoolman DB (managed by `spoolman-rs`).
//! Path comes from server config.
//!
//! Uses `SqlitePool` directly — no `AnyPool`, typed binds throughout.
//! Migrations are tracked in `schema_migrations` and each runs exactly once
//! (see [`MIGRATIONS`] and CLAUDE.md "Adding a migration").

use std::path::Path;

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
    SqlitePool,
};

use crate::error::AppError;

/// Embedded initial schema (all tables, idempotent via IF NOT EXISTS).
const SCHEMA_SQL: &str = include_str!("../migrations/0001_initial.sql");

/// Migrations from before tracking (0002–0021), grouped by migration id. The old
/// runner ran every statement on every start, so they are all idempotent ("duplicate
/// column" skipped). Frozen: never edit or append; new migrations go in [`MIGRATIONS`].
const LEGACY: &[(&str, &[&str])] = &[
    // 0002: TLS fingerprint pinning for Bambu printers.
    ("0002_tls_fingerprint", &[
    "ALTER TABLE printer ADD COLUMN tls_fingerprint TEXT",
    ]),
    // 0003: Path failover timing settings.
    ("0003_path_settings", &[
    "ALTER TABLE printer ADD COLUMN fail_after_checks INTEGER NOT NULL DEFAULT 3",
    "ALTER TABLE printer ADD COLUMN return_after_secs  INTEGER NOT NULL DEFAULT 60",
    ]),
    // 0004: SSH host key presented after a change, awaiting approval.
    ("0004_ssh_pending_key", &[
    "ALTER TABLE printer_ssh ADD COLUMN pending_host_key_fingerprint TEXT",
    ]),
    // 0005: idle auto-close for SSH connections (seconds, 0 = never).
    ("0005_ssh_idle_timeout", &[
    "ALTER TABLE printer_ssh ADD COLUMN idle_timeout_secs INTEGER NOT NULL DEFAULT 900",
    ]),
    // 0006: single admin, server-side sessions, API keys (tokens stored as SHA-256).
    ("0006_auth", &[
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
    ]),
    // 0007: Library index + parsed file facts (see migrations/0007_library.sql).
    ("0007_library", &[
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
    ]),
    // 0008: slicer profiles per printer + plate-clear + auto-start (3.3 + 3.4).
    ("0008_send", &[
    "ALTER TABLE printer ADD COLUMN slicer_profiles TEXT NOT NULL DEFAULT '[]'",
    "ALTER TABLE printer ADD COLUMN plate_clear INTEGER NOT NULL DEFAULT 1",
    "ALTER TABLE printer ADD COLUMN auto_start_from_queue INTEGER NOT NULL DEFAULT 1",
    ]),
    // 0009: printer queues + fleet queue (3.5, see migrations/0009_queue.sql).
    ("0009_queue", &[
    "CREATE TABLE IF NOT EXISTS queue_item (\
       id INTEGER PRIMARY KEY NOT NULL, file_id INTEGER NOT NULL, file_name TEXT NOT NULL, \
       source TEXT NOT NULL DEFAULT 'manual', added_by TEXT NOT NULL, added_at TEXT NOT NULL, \
       status TEXT NOT NULL DEFAULT 'waiting', \
       printer_id INTEGER REFERENCES printer(id) ON DELETE SET NULL, \
       from_fleet INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL DEFAULT 0, \
       error TEXT, updated_at TEXT NOT NULL)",
    "CREATE INDEX IF NOT EXISTS ix_queue_item_status ON queue_item (status)",
    ]),
    // 0010: job engine (3.6, see migrations/0010_jobs.sql).
    ("0010_jobs", &[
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
    ]),
    // 0011: tracked filaments (4.3, see migrations/0011_inventory.sql).
    ("0011_inventory", &[
    "CREATE TABLE IF NOT EXISTS tracked_filament (\
       filament_id INTEGER PRIMARY KEY NOT NULL, \
       target INTEGER NOT NULL, \
       buy_below INTEGER NOT NULL, \
       updated_at TEXT NOT NULL)",
    ]),
    // 0012: templates + projects (5.1, see migrations/0012_projects.sql).
    ("0012_projects", &[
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
    ]),
    // 0013: filament slots per file (5.2, see migrations/0013_slots.sql).
    ("0013_slots", &[
    "ALTER TABLE file_meta ADD COLUMN slot_kind TEXT",
    "ALTER TABLE file_meta ADD COLUMN slots_json TEXT",
    ]),
    // 0014: maintenance tasks + service log (5.3, see migrations/0014_maintenance.sql).
    ("0014_maintenance", &[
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
    ]),
    // 0015: open Attention items unique per (printer, kind) (session 32, see
    ("0015_attention_unique", &[
    // migrations/0015_attention_unique.sql). Clear duplicates (keep the oldest
    // open one), then enforce it.
    "UPDATE attention_item SET cleared_at = COALESCE(cleared_at, created_at) \
     WHERE cleared_at IS NULL AND id NOT IN (\
       SELECT MIN(id) FROM attention_item WHERE cleared_at IS NULL \
       GROUP BY COALESCE(printer_id, -1), kind)",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_attention_item_open \
     ON attention_item (COALESCE(printer_id, -1), kind) WHERE cleared_at IS NULL",
    ]),
    // 0016: calibration history (5.4, see migrations/0016_calibration.sql).
    ("0016_calibration", &[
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
    ]),
    // 0017: MCP access per API key (6.5, see migrations/0017_mcp.sql).
    ("0017_mcp", &[
    "CREATE TABLE IF NOT EXISTS mcp_key_policy (\
       api_key_id INTEGER PRIMARY KEY NOT NULL REFERENCES api_key(id) ON DELETE CASCADE, \
       tools_json TEXT, allow_destructive INTEGER NOT NULL DEFAULT 0, \
       rate_per_minute INTEGER NOT NULL DEFAULT 60, updated_at TEXT NOT NULL)",
    ]),
    // 0018: one open job per printer (see migrations/0018_job_open_unique.sql). Keep
    ("0018_job_open_unique", &[
    // the oldest running job per printer, close the rest, then enforce it.
    "UPDATE job SET end_state = 'error', ended_at = COALESCE(ended_at, started_at), \
     error = 'duplicate job opened by a start race (merged by migration 0018)', \
     deduct_state = 'skipped' \
     WHERE end_state = 'running' AND printer_id IS NOT NULL \
     AND id NOT IN (SELECT MIN(id) FROM job WHERE end_state = 'running' GROUP BY printer_id)",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_job_open_printer \
     ON job (printer_id) WHERE end_state = 'running'",
    ]),
    // 0019: Bambu Cloud accounts (doc 07 §B, see migrations/0019_bambu_account.sql).
    ("0019_bambu_account", &[
    "CREATE TABLE IF NOT EXISTS bambu_account (\
       id INTEGER PRIMARY KEY NOT NULL, label TEXT NOT NULL, \
       region TEXT NOT NULL CHECK (region IN ('global', 'china')), email TEXT NOT NULL, \
       token TEXT, token_expires_at TEXT, last_ok_at TEXT, last_error TEXT, \
       created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    "ALTER TABLE printer ADD COLUMN bambu_account_id INTEGER \
     REFERENCES bambu_account(id) ON DELETE SET NULL",
    ]),
    // 0020: Bambu Cloud transport (doc 07 §B session 3, see migrations/0020_bambu_token_rejected.sql).
    ("0020_bambu_token_rejected", &[
    // Set when Bambu refuses the stored token; nothing retries until it is replaced.
    "ALTER TABLE bambu_account ADD COLUMN token_rejected_at TEXT",
    ]),
    // 0021: the filament a swatch print is for (see migrations/0021_swatch_job.sql).
    ("0021_swatch_job", &[
    // Already present on databases that ran the pre-rebase 0018: "duplicate column" is skipped.
    "ALTER TABLE job ADD COLUMN swatch_filament_id INTEGER",
    ]),
];

/// Number of `PRAGMA user_version` steps the legacy list stands for: the old runner
/// counted one per statement (50) plus the initial schema. Fixed forever.
const LEGACY_SCHEMA_VERSION: u32 = 51;

/// One tracked migration: a stable id (`NNNN_name`, the file name under
/// `migrations/` without `.sql`) and its SQL, one or more statements.
///
/// Each runs exactly once, inside a transaction together with its
/// `schema_migrations` row. Never edit one that has shipped; add a new one.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub id: &'static str,
    pub sql: &'static str,
}

/// Migrations added after tracking began (0022 onward), applied in order.
/// Append only, e.g.
/// `Migration { id: "0022_x", sql: include_str!("../migrations/0022_x.sql") }`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        id: "0022_watch_only_queue_to_fleet",
        sql: include_str!("../migrations/0022_watch_only_queue_to_fleet.sql"),
    },
    Migration {
        id: "0023_octoprint_filament",
        sql: include_str!("../migrations/0023_octoprint_filament.sql"),
    },
    Migration {
        id: "0024_printer_username",
        sql: include_str!("../migrations/0024_printer_username.sql"),
    },
    Migration {
        id: "0025_marlin_settings",
        sql: include_str!("../migrations/0025_marlin_settings.sql"),
    },
    Migration {
        id: "0026_printer_camera_url",
        sql: include_str!("../migrations/0026_printer_camera_url.sql"),
    },
    Migration {
        id: "0027_bambu_lan_control",
        sql: include_str!("../migrations/0027_bambu_lan_control.sql"),
    },
    // Shares number 0027 and is not renumbered: databases that ran this branch
    // already recorded the id, and running it twice would stop startup.
    Migration {
        id: "0027_printer_connect_token",
        sql: include_str!("../migrations/0027_printer_connect_token.sql"),
    },
    Migration {
        id: "0028_usage_ledger",
        sql: include_str!("../migrations/0028_usage_ledger.sql"),
    },
    Migration {
        id: "0029_push_subscription",
        sql: include_str!("../migrations/0029_push_subscription.sql"),
    },
    Migration {
        id: "0030_fail_category",
        sql: include_str!("../migrations/0030_fail_category.sql"),
    },
    Migration {
        id: "0031_printer_slicer_key",
        sql: include_str!("../migrations/0031_printer_slicer_key.sql"),
    },
    Migration {
        id: "0032_shaketune",
        sql: include_str!("../migrations/0032_shaketune.sql"),
    },
    Migration {
        id: "0033_slicer",
        sql: include_str!("../migrations/0033_slicer.sql"),
    },
    Migration {
        id: "0034_slicer_per_nozzle",
        sql: include_str!("../migrations/0034_slicer_per_nozzle.sql"),
    },
    Migration {
        id: "0035_users",
        sql: include_str!("../migrations/0035_users.sql"),
    },
    Migration {
        id: "0036_models_web",
        sql: include_str!("../migrations/0036_models_web.sql"),
    },
    Migration {
        id: "0037_bambu_account_owner",
        sql: include_str!("../migrations/0037_bambu_account_owner.sql"),
    },
    Migration {
        id: "0038_makerworld_default",
        sql: include_str!("../migrations/0038_makerworld_default.sql"),
    },
    Migration {
        id: "0039_printables_account",
        sql: include_str!("../migrations/0039_printables_account.sql"),
    },
    Migration {
        id: "0040_plate_number",
        sql: include_str!("../migrations/0040_plate_number.sql"),
    },
];

/// `(old id, new id)`: migrations renumbered after they had already run somewhere.
/// `0036_models_web` ran on the owner's dev database as `0035_models_web` before
/// `0035_users` took that number on main.
const RENAMED_MIGRATIONS: &[(&str, &str)] = &[("0035_models_web", "0036_models_web")];

/// Schema level of this build: the legacy level plus one per [`MIGRATIONS`] entry.
/// Written to `PRAGMA user_version` on connect (never lowered), so a backup can tell
/// whether its `foreman.db` came from a newer Foreman.
pub const SCHEMA_VERSION: u32 = LEGACY_SCHEMA_VERSION + MIGRATIONS.len() as u32;

/// Read `PRAGMA user_version` (0 for databases from before session 35).
pub async fn schema_version(pool: &SqlitePool) -> Result<u32, AppError> {
    let v: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(u32::try_from(v).unwrap_or(0))
}

fn db_err(context: &str) -> impl Fn(sqlx::Error) -> AppError + '_ {
    move |e| AppError::Database(format!("{context}: {e}"))
}

const NOW_SQL: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// Foreman-native database handle.
#[derive(Debug, Clone)]
pub struct ForemanDb {
    pub pool: SqlitePool,
}

impl ForemanDb {
    /// Open (or create) the Foreman SQLite database at `path` and bring its schema
    /// up to date: every migration in [`MIGRATIONS`] not yet recorded in
    /// `schema_migrations` runs once. A failing migration stops startup.
    pub async fn connect(path: &Path) -> Result<Self, AppError> {
        Self::open(path, MIGRATIONS).await
    }

    async fn open(path: &Path, migrations: &[Migration]) -> Result<Self, AppError> {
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

        let tracked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        )
        .fetch_one(&pool)
        .await
        .map_err(db_err("read schema_migrations"))?;
        if tracked == 0 {
            Self::bootstrap(&pool).await?;
        }
        Self::apply(&pool, migrations).await?;

        Ok(ForemanDb { pool })
    }

    /// First start with migration tracking. A database at the legacy level (51) or
    /// above already ran every legacy statement (the old runner ran them all on every
    /// start): record them as applied without running anything. A fresh or older
    /// database runs the initial schema and the legacy statements the old way
    /// (idempotent, "duplicate column" skipped) once, then records them.
    async fn bootstrap(pool: &SqlitePool) -> Result<(), AppError> {
        let version = schema_version(pool).await?;
        let run_legacy = version < LEGACY_SCHEMA_VERSION;
        if run_legacy {
            tracing::info!(user_version = version, "foreman db: applying legacy schema");
            // Outside the transaction: it sets journal_mode, which SQLite refuses inside one.
            Self::run_schema(pool).await?;
        } else {
            tracing::info!(
                user_version = version,
                "foreman db: recording legacy migrations as applied"
            );
        }

        let mut tx = pool.begin().await.map_err(db_err("begin bootstrap"))?;
        if run_legacy {
            for (id, stmts) in LEGACY {
                for stmt in *stmts {
                    if let Err(e) = sqlx::query(*stmt).execute(&mut *tx).await {
                        if !e.to_string().contains("duplicate column") {
                            return Err(AppError::Database(format!(
                                "migration {id} failed, nothing was applied: {e}\nSQL: {stmt}"
                            )));
                        }
                    }
                }
            }
        }
        sqlx::query(
            "CREATE TABLE schema_migrations (\
               id TEXT PRIMARY KEY NOT NULL, applied_at TEXT NOT NULL)",
        )
        .execute(&mut *tx)
        .await
        .map_err(db_err("create schema_migrations"))?;
        let ids = std::iter::once("0001_initial").chain(LEGACY.iter().map(|(id, _)| *id));
        for id in ids {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO schema_migrations (id, applied_at) VALUES (?, {NOW_SQL})"
            )))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err("record legacy migration"))?;
        }
        if version < LEGACY_SCHEMA_VERSION {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "PRAGMA user_version = {LEGACY_SCHEMA_VERSION}"
            )))
            .execute(&mut *tx)
            .await
            .map_err(db_err("set user_version"))?;
        }
        tx.commit().await.map_err(db_err("commit bootstrap"))?;
        Ok(())
    }

    /// Run each migration not yet in `schema_migrations`, in order, each in its own
    /// transaction with its record. On failure the transaction rolls back and the
    /// error names the migration. Then raise `user_version` to match (never lower).
    async fn apply(pool: &SqlitePool, migrations: &[Migration]) -> Result<(), AppError> {
        // A migration that ran on a dev database under an id it later gave up to
        // another branch keeps its record under the new id, so it doesn't run twice.
        for (old, new) in RENAMED_MIGRATIONS {
            sqlx::query(
                "UPDATE schema_migrations SET id = ?2 WHERE id = ?1 \
                 AND NOT EXISTS (SELECT 1 FROM schema_migrations WHERE id = ?2)",
            )
            .bind(old)
            .bind(new)
            .execute(pool)
            .await
            .map_err(db_err("rename schema_migrations"))?;
        }
        let applied: std::collections::HashSet<String> =
            sqlx::query_scalar("SELECT id FROM schema_migrations")
                .fetch_all(pool)
                .await
                .map_err(db_err("read schema_migrations"))?
                .into_iter()
                .collect();

        let mut done = 0u32;
        for m in migrations {
            if applied.contains(m.id) {
                done += 1;
                continue;
            }
            let fail = |e: sqlx::Error| {
                AppError::Database(format!(
                    "migration {} failed and was rolled back; Foreman cannot start until \
                     it is fixed: {e}",
                    m.id
                ))
            };
            let mut tx = pool.begin().await.map_err(fail)?;
            sqlx::raw_sql(m.sql).execute(&mut *tx).await.map_err(fail)?;
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO schema_migrations (id, applied_at) VALUES (?, {NOW_SQL})"
            )))
            .bind(m.id)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
            tx.commit().await.map_err(fail)?;
            tracing::info!(migration = m.id, "foreman db: migration applied");
            done += 1;
        }

        let target = LEGACY_SCHEMA_VERSION + done;
        if schema_version(pool).await? < target {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "PRAGMA user_version = {target}"
            )))
            .execute(pool)
            .await
            .map_err(db_err("set user_version"))?;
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

/// Test helper: make a database look like one last opened by a build from before
/// migration tracking, at `user_version` `version`.
/// Tracked migrations are undone too (a pre-tracking database never had them), so
/// each [`MIGRATIONS`] entry adds its undo statements here.
#[cfg(test)]
pub(crate) async fn reset_to_pre_tracking(pool: &SqlitePool, version: u32) {
    // Only what is present is undone (CI saw a column missing here that local
    // runs had; an absent table or column is already "undone").
    // 0023_octoprint_filament (table; its columns and later ones below)
    sqlx::query("DROP TABLE IF EXISTS printer_spool")
        .execute(pool)
        .await
        .expect("undo 0023 table");
    // 0027_printer_connect_token (its index, before the column goes)
    sqlx::query("DROP INDEX IF EXISTS printer_connect_token_hash")
        .execute(pool)
        .await
        .expect("undo 0027 index");
    // 0037_bambu_account_owner: its index (the column is in UNDO_COLUMNS)
    sqlx::query("DROP INDEX IF EXISTS bambu_account_user")
        .execute(pool)
        .await
        .expect("undo 0037 index");
    // 0039_printables_account (references user)
    sqlx::query("DROP TABLE IF EXISTS printables_account")
        .execute(pool)
        .await
        .expect("undo 0039 table");
    // 0035_users (tables; the user_id columns are in UNDO_COLUMNS)
    for table in ["audit_event", "user_link"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP TABLE IF EXISTS {table}")))
            .execute(pool)
            .await
            .expect("undo 0035 table");
    }
    // 0029_push_subscription
    sqlx::query("DROP TABLE IF EXISTS push_subscription")
        .execute(pool)
        .await
        .expect("undo 0029 table");
    // 0028_usage_ledger
    sqlx::query("DROP TABLE IF EXISTS usage_ledger")
        .execute(pool)
        .await
        .expect("undo 0028 table");
    const UNDO_COLUMNS: &[(&str, &str)] = &[
        ("job", "usage_source"),
        ("job", "progress_confirmed"),
        ("job", "outcome_confirmed"),
        // 0024_printer_username
        ("printer", "username"),
        // 0025_marlin_settings
        ("printer", "marlin_settings"),
        // 0026_printer_camera_url
        ("printer", "camera_url"),
        // 0027_printer_connect_token
        ("printer", "connect_token_hash"),
        // 0027_bambu_lan_control
        ("printer", "bambu_firmware"),
        ("printer", "lan_developer_mode"),
        ("file_meta", "bed_type"),
        // 0030_fail_category
        ("job", "fail_category"),
        // 0031_printer_slicer_key
        ("api_key", "printer_id"),
        // 0035_users
        ("auth_session", "user_id"),
        ("api_key", "user_id"),
        // 0036_models_web
        ("bambu_account", "makerworld_use"),
        ("bambu_account", "makerworld_daily_limit"),
        ("bambu_account", "makerworld_blocked_until"),
        // 0037_bambu_account_owner
        ("bambu_account", "user_id"),
        ("attention_item", "user_id"),
        // 0040_plate_number
        ("queue_item", "plate"),
        ("project_plate", "plate"),
    ];
    for (table, column) in UNDO_COLUMNS {
        let present: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = '{column}'"
        )))
        .fetch_one(pool)
        .await
        .expect("table info");
        if present > 0 {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} DROP COLUMN {column}"
            )))
            .execute(pool)
            .await
            .expect("undo tracked column");
        }
    }
    // 0035_users: the table its columns pointed at.
    sqlx::query("DROP TABLE IF EXISTS user")
        .execute(pool)
        .await
        .expect("undo 0035 user");
    sqlx::query("DROP TABLE schema_migrations")
        .execute(pool)
        .await
        .expect("drop schema_migrations");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PRAGMA user_version = {version}"
    )))
    .execute(pool)
    .await
    .expect("set user_version");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A pre-tracking database below the legacy level runs the legacy statements once
    /// on bootstrap. One from before 0018 holds two open jobs on one printer: reconnecting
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
        reset_to_pre_tracking(&db.pool, 50).await;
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
        reset_to_pre_tracking(&db.pool, 50).await;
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
    /// 0022: waiting jobs on Bambu (watch-only) lanes go to the end of the fleet
    /// queue in their lane order; running jobs and other printers' lanes stay.
    #[tokio::test]
    async fn migration_0022_moves_watch_only_lanes_to_the_fleet_queue() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::open(&path, &[]).await.expect("open");
        for stmt in [
            "INSERT INTO printer (id, name, firmware, tags, created_at, updated_at) VALUES \
             (1, 'A1', 'bambu', '[]', 't', 't'), (2, 'HellV0', 'moonraker', '[]', 't', 't')",
            "INSERT INTO queue_item (id, file_id, file_name, added_by, added_at, status, \
             printer_id, from_fleet, position, updated_at) VALUES \
             (1, 1, 'fleet.gcode', 'a', 't', 'waiting', NULL, 0, 0, 't'), \
             (2, 1, 'b1.gcode', 'a', 't', 'waiting', 1, 1, 0, 't'), \
             (3, 1, 'b2.gcode', 'a', 't', 'waiting', 1, 0, 1, 't'), \
             (4, 1, 'running.gcode', 'a', 't', 'printing', 1, 0, 0, 't'), \
             (5, 1, 'klipper.gcode', 'a', 't', 'waiting', 2, 0, 0, 't')",
        ] {
            sqlx::query(stmt).execute(&db.pool).await.expect("seed");
        }
        db.pool.close().await;

        let db = ForemanDb::connect(&path).await.expect("reconnect");
        let rows: Vec<(i64, Option<i64>, i64, i64)> = sqlx::query_as(
            "SELECT id, printer_id, position, from_fleet FROM queue_item ORDER BY id",
        )
        .fetch_all(&db.pool)
        .await
        .expect("rows");
        assert_eq!(
            rows,
            [
                (1, None, 0, 0),
                (2, None, 1, 0),
                (3, None, 2, 0),
                (4, Some(1), 0, 0),
                (5, Some(2), 0, 0),
            ]
        );
    }

    // --- migration tracking ---------------------------------------------------

    const COUNTER_TABLE: Migration = Migration {
        id: "9000_test_counter",
        sql: "CREATE TABLE test_counter (n INTEGER NOT NULL); \
              INSERT INTO test_counter (n) VALUES (0);",
    };
    /// A data migration: re-running it would be visible in the counter.
    const BUMP: Migration = Migration {
        id: "9001_test_bump",
        sql: "UPDATE test_counter SET n = n + 1;",
    };
    /// Changes data, then fails: everything it did must roll back.
    const BROKEN: Migration = Migration {
        id: "9002_test_broken",
        sql: "UPDATE test_counter SET n = n + 100; \
              INSERT INTO no_such_table (x) VALUES (1);",
    };

    async fn applied_ids(pool: &SqlitePool) -> Vec<String> {
        sqlx::query_scalar("SELECT id FROM schema_migrations ORDER BY id")
            .fetch_all(pool)
            .await
            .expect("ids")
    }

    async fn counter(pool: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT n FROM test_counter")
            .fetch_one(pool)
            .await
            .expect("counter")
    }

    fn legacy_ids() -> Vec<String> {
        std::iter::once("0001_initial")
            .chain(LEGACY.iter().map(|(id, _)| *id))
            .map(String::from)
            .collect()
    }

    /// The legacy level is what the old per-statement runner wrote: frozen at 51.
    #[test]
    fn legacy_level_matches_old_statement_count() {
        let stmts: usize = LEGACY.iter().map(|(_, s)| s.len()).sum();
        assert_eq!(stmts as u32 + 1, LEGACY_SCHEMA_VERSION);
        assert_eq!(LEGACY.len(), 20, "0002..=0021");
        assert_eq!(LEGACY.last().map(|(id, _)| *id), Some("0021_swatch_job"));
    }

    /// A fresh database gets the full schema, every migration recorded once, and
    /// the matching user_version.
    #[tokio::test]
    async fn fresh_db_applies_everything_once() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::open(&path, &[COUNTER_TABLE, BUMP])
            .await
            .expect("open");
        let mut want = legacy_ids();
        want.extend(["9000_test_counter".into(), "9001_test_bump".into()]);
        assert_eq!(applied_ids(&db.pool).await, want);
        assert_eq!(swatch_columns(&db.pool).await, 1, "legacy ran on fresh db");
        assert_eq!(counter(&db.pool).await, 1);
        assert_eq!(
            schema_version(&db.pool).await.expect("v"),
            LEGACY_SCHEMA_VERSION + 2
        );
    }

    /// An existing database at user_version 51 without tracking is bootstrapped by
    /// recording, not running: the legacy UPDATE (0018) and CREATE INDEX do not re-run.
    #[tokio::test]
    async fn existing_db_at_51_bootstraps_without_rerunning() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::connect(&path).await.expect("connect");
        sqlx::query("DROP INDEX ux_job_open_printer")
            .execute(&db.pool)
            .await
            .expect("drop index");
        sqlx::query(
            "INSERT INTO printer (id, name, firmware, tags, sort_order, created_at, updated_at) \
             VALUES (1, 'P', 'moonraker', '[]', 0, 'x', 'x')",
        )
        .execute(&db.pool)
        .await
        .expect("printer");
        for id in [1, 2] {
            sqlx::query(
                "INSERT INTO job (id, printer_id, printer_name, file_name, started_at) \
                 VALUES (?, 1, 'P', 'f', '2026-01-01T00:00:00Z')",
            )
            .bind(id)
            .execute(&db.pool)
            .await
            .expect("job");
        }
        reset_to_pre_tracking(&db.pool, 51).await;
        db.pool.close().await;

        let db = ForemanDb::connect(&path).await.expect("reconnect");
        // Legacy is recorded, not re-run; the tracked migrations then run once.
        let mut want = legacy_ids();
        want.extend(MIGRATIONS.iter().map(|m| m.id.to_owned()));
        assert_eq!(applied_ids(&db.pool).await, want);
        let running: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM job WHERE end_state = 'running'")
                .fetch_one(&db.pool)
                .await
                .expect("count");
        assert_eq!(running, 2, "0018's UPDATE must not re-run");
        let index: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'ux_job_open_printer'",
        )
        .fetch_one(&db.pool)
        .await
        .expect("index");
        assert_eq!(index, 0, "0018's CREATE INDEX must not re-run");
        assert_eq!(schema_version(&db.pool).await.expect("v"), SCHEMA_VERSION);
    }

    /// A data migration runs exactly once across three restarts.
    #[tokio::test]
    async fn data_migration_runs_once_across_restarts() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        // First start: an existing (bootstrapped) DB from before these migrations.
        ForemanDb::connect(&path)
            .await
            .expect("first")
            .pool
            .close()
            .await;
        for _ in 0..3 {
            let db = ForemanDb::open(&path, &[COUNTER_TABLE, BUMP])
                .await
                .expect("restart");
            assert_eq!(counter(&db.pool).await, 1);
            db.pool.close().await;
        }
        let db = ForemanDb::open(&path, &[COUNTER_TABLE, BUMP])
            .await
            .expect("open");
        let rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM schema_migrations WHERE id = '9001_test_bump'",
        )
        .fetch_one(&db.pool)
        .await
        .expect("rows");
        assert_eq!(rows, 1);
    }

    /// A failing migration rolls back (data and record), blocks startup with an
    /// error naming it, and keeps blocking on the next start.
    #[tokio::test]
    async fn failing_migration_rolls_back_and_blocks_startup() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        ForemanDb::open(&path, &[COUNTER_TABLE, BUMP])
            .await
            .expect("good")
            .pool
            .close()
            .await;
        for _ in 0..2 {
            let err = ForemanDb::open(&path, &[COUNTER_TABLE, BUMP, BROKEN])
                .await
                .expect_err("must not start")
                .to_string();
            assert!(err.contains("9002_test_broken"), "{err}");
            assert!(err.contains("rolled back"), "{err}");
        }
        let db = ForemanDb::open(&path, &[COUNTER_TABLE, BUMP])
            .await
            .expect("reopen without it");
        assert_eq!(counter(&db.pool).await, 1, "the +100 was rolled back");
        assert!(!applied_ids(&db.pool)
            .await
            .contains(&"9002_test_broken".to_string()));
        assert_eq!(
            schema_version(&db.pool).await.expect("v"),
            LEGACY_SCHEMA_VERSION + 2
        );
    }

    /// user_version is never lowered: a database from a newer build keeps its level,
    /// so backup restore can still tell it is newer.
    #[tokio::test]
    async fn newer_user_version_is_kept() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::connect(&path).await.expect("connect");
        let newer = SCHEMA_VERSION + 5;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "PRAGMA user_version = {newer}"
        )))
        .execute(&db.pool)
        .await
        .expect("bump");
        db.pool.close().await;
        let db = ForemanDb::connect(&path).await.expect("reconnect");
        assert_eq!(schema_version(&db.pool).await.expect("v"), newer);
        // Same on first start with tracking.
        reset_to_pre_tracking(&db.pool, newer).await;
        db.pool.close().await;
        let db = ForemanDb::connect(&path).await.expect("bootstrap");
        assert_eq!(schema_version(&db.pool).await.expect("v"), newer);
    }

    /// A database that ran models_web as `0035_models_web` starts cleanly: the record
    /// moves to `0036_models_web` instead of re-adding the columns.
    #[tokio::test]
    async fn renumbered_migration_is_not_rerun() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let db = ForemanDb::connect(&path).await.expect("connect");
        sqlx::query(
            "UPDATE schema_migrations SET id = '0035_models_web' WHERE id = '0036_models_web'",
        )
        .execute(&db.pool)
        .await
        .expect("old id");
        db.pool.close().await;
        let db = ForemanDb::connect(&path).await.expect("reconnect");
        let ids = applied_ids(&db.pool).await;
        assert!(ids.contains(&"0036_models_web".to_string()));
        assert!(!ids.contains(&"0035_models_web".to_string()));
        assert_eq!(schema_version(&db.pool).await.expect("v"), SCHEMA_VERSION);
    }

    /// 0038 keeps the account MakerWorld downloads used: the marked shared account, else
    /// the first signed-in one; none when the old switch was off.
    #[tokio::test]
    async fn makerworld_default_keeps_the_account_in_use() {
        use crate::{bambu_cloud::Region, repo::bambu_account as ba};
        async fn rerun_0038(path: &std::path::Path, fallback: Option<&str>) -> SqlitePool {
            let db = ForemanDb::connect(path).await.expect("connect");
            sqlx::query("DELETE FROM schema_migrations WHERE id = '0038_makerworld_default'")
                .execute(&db.pool)
                .await
                .expect("forget 0038");
            sqlx::query("DELETE FROM setting WHERE key LIKE 'models_web.makerworld_%'")
                .execute(&db.pool)
                .await
                .expect("clear");
            if let Some(v) = fallback {
                crate::repo::setting::set(&db.pool, "models_web.makerworld_shared_fallback", v)
                    .await
                    .expect("switch");
            }
            db.pool.close().await;
            ForemanDb::connect(path).await.expect("rerun").pool
        }
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("foreman.db");
        let pool = ForemanDb::connect(&path).await.expect("connect").pool;
        let a = ba::create(&pool, "A", Region::Global, "a@example.com")
            .await
            .expect("a");
        let b = ba::create(&pool, "B", Region::Global, "b@example.com")
            .await
            .expect("b");
        ba::set_token(&pool, a.id, "enc:v1:a", None)
            .await
            .expect("ta");
        ba::set_token(&pool, b.id, "enc:v1:b", None)
            .await
            .expect("tb");
        pool.close().await;

        // Nothing marked, switch on (unset): the first signed-in shared account.
        let pool = rerun_0038(&path, None).await;
        let d = ba::makerworld_default(&pool)
            .await
            .expect("d")
            .expect("set");
        assert_eq!(d.id, a.id);
        assert!(ba::get(&pool, a.id).await.expect("a").makerworld_use);
        // B marked: B.
        ba::set_makerworld_use(&pool, b.id, true)
            .await
            .expect("b on");
        pool.close().await;
        let pool = rerun_0038(&path, Some("1")).await;
        let d = ba::makerworld_default(&pool)
            .await
            .expect("d")
            .expect("set");
        assert_eq!(d.id, b.id);
        assert!(!ba::get(&pool, a.id).await.expect("a").makerworld_use);
        let switch = crate::repo::setting::get(&pool, "models_web.makerworld_shared_fallback")
            .await
            .expect("s");
        assert_eq!(switch, None, "the old switch is gone");
        pool.close().await;
        // Switch off: no default, and no shared account stays marked.
        let pool = rerun_0038(&path, Some("0")).await;
        assert!(ba::makerworld_default(&pool).await.expect("d").is_none());
        assert!(!ba::get(&pool, b.id).await.expect("b").makerworld_use);
    }
}
