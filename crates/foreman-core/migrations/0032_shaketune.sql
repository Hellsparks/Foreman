-- Migration 0032: Shake&Tune run history (doc 15).
-- 0031 is taken by the slicer key migration (another branch).
-- shaketune_run: one row per result graph copied from a printer. png_path and
--   raw_path are relative to the data directory; the *_json columns hold what
--   foreman-core::shaketune computed or read from the console.
CREATE TABLE IF NOT EXISTS shaketune_run (
    id           INTEGER PRIMARY KEY NOT NULL,
    printer_id   INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    kind         TEXT    NOT NULL,
    stem         TEXT    NOT NULL,
    ran_at       TEXT    NOT NULL,
    imported_at  TEXT    NOT NULL,
    source       TEXT    NOT NULL,
    params_json  TEXT,
    console_json TEXT,
    metrics_json TEXT,
    curves_json  TEXT,
    png_path     TEXT,
    raw_path     TEXT,
    st_version   TEXT,
    note         TEXT,
    note_by      TEXT,
    note_at      TEXT,
    is_baseline  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (printer_id, kind, stem)
);
CREATE INDEX IF NOT EXISTS ix_shaketune_run_printer ON shaketune_run (printer_id, ran_at);
-- One baseline per printer per kind.
CREATE UNIQUE INDEX IF NOT EXISTS ix_shaketune_run_baseline
    ON shaketune_run (printer_id, kind) WHERE is_baseline = 1;
CREATE TABLE IF NOT EXISTS shaketune_tag (
    id   INTEGER PRIMARY KEY NOT NULL,
    name TEXT    NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS shaketune_run_tag (
    run_id INTEGER NOT NULL REFERENCES shaketune_run(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES shaketune_tag(id) ON DELETE CASCADE,
    PRIMARY KEY (run_id, tag_id)
);
