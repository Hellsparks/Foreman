-- Filament engine (doc 11): one row per deduction, so a spool's remaining weight and its
-- range come from a ledger and every deduction happens exactly once.
--
-- grams_*: grams USED (best / lowest / highest). A reweigh row carries the delta that took
--   the spool to the entered weight (negative when the spool turned out heavier); its
--   min = max = best, and it resets the range of everything before it.
-- key: idempotency. Rows written by the engine carry "job:<id>:tool:<n>:<kind>" and the
--   key is unique, so a restart or a duplicate event cannot count a deduction twice.
-- applied_best: how many of grams_best have been pushed into the spool's used_weight in
--   Spoolman. A live row grows as progress moves; the engine pushes the difference, so a
--   crash between "row written" and "Spoolman updated" is repaired on the next start.

CREATE TABLE IF NOT EXISTS usage_ledger (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    key           TEXT UNIQUE,
    job_id        INTEGER,
    tool          INTEGER NOT NULL DEFAULT 0,
    spool_id      INTEGER NOT NULL,
    kind          TEXT    NOT NULL CHECK (kind IN ('live', 'reconcile', 'stop', 'measured', 'reweigh')),
    grams_best    REAL    NOT NULL,
    grams_min     REAL    NOT NULL,
    grams_max     REAL    NOT NULL,
    applied_best  REAL    NOT NULL DEFAULT 0,
    note          TEXT,
    created_at    TEXT    NOT NULL,
    updated_at    TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS ix_usage_ledger_spool ON usage_ledger (spool_id, id);
CREATE INDEX IF NOT EXISTS ix_usage_ledger_job ON usage_ledger (job_id);

-- Today's deductions are already inside Spoolman's used_weight: record each as an exact,
-- already-applied row, so nothing is counted twice and existing spools start with range 0.
INSERT OR IGNORE INTO usage_ledger
    (key, job_id, tool, spool_id, kind, grams_best, grams_min, grams_max, applied_best, note, created_at, updated_at)
SELECT
    'job:' || j.id || ':tool:' || CAST(json_extract(t.value, '$.index') AS INTEGER) || ':'
        || CASE WHEN j.end_state = 'complete' THEN 'reconcile' ELSE 'stop' END,
    j.id,
    CAST(json_extract(t.value, '$.index') AS INTEGER),
    CAST(json_extract(t.value, '$.spool_id') AS INTEGER),
    CASE WHEN j.end_state = 'complete' THEN 'reconcile' ELSE 'stop' END,
    json_extract(t.value, '$.grams_deducted'),
    json_extract(t.value, '$.grams_deducted'),
    json_extract(t.value, '$.grams_deducted'),
    json_extract(t.value, '$.grams_deducted'),
    'migrated from the job row',
    COALESCE(j.ended_at, j.started_at),
    COALESCE(j.ended_at, j.started_at)
FROM job j, json_each(j.tools_json) t
WHERE j.deduct_state = 'done'
  AND json_extract(t.value, '$.spool_id') IS NOT NULL
  AND json_extract(t.value, '$.grams_deducted') > 0;
