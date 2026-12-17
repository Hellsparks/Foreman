-- Migration 0035: Models tab (doc 24 W4, W8, W12).
--
-- library_source: where an imported Library file came from. One row per imported file
--   (a Printables import of three files writes three rows). remote_variant_id is the
--   MakerWorld instance id or the Printables `<type>:<file id>`, '' when none. The
--   import dedupes on (site, remote_model_id, remote_variant_id) among live entries.
-- makerworld_download: one row per MakerWorld download, for the daily limit. The count
--   is distinct design_id per account per UTC day (a second profile of the same model
--   on the same day counts once). Rows older than 30 days are deleted on insert.
-- bambu_account.makerworld_use: this account downloads for MakerWorld (one at most;
--   with none set, the first signed-in account is used).
-- bambu_account.makerworld_daily_limit: empty by default; filled with the count seen
--   when MakerWorld first refuses a download for the limit.
-- bambu_account.makerworld_blocked_until: after a limit refusal, imports wait until
--   then (RFC 3339; the next UTC midnight until a reset time is observed).

CREATE TABLE IF NOT EXISTS library_source (
    entry_id          INTEGER PRIMARY KEY NOT NULL
                      REFERENCES library_entry(id) ON DELETE CASCADE,
    site              TEXT NOT NULL CHECK (site IN ('makerworld', 'printables')),
    remote_model_id   TEXT NOT NULL,
    remote_variant_id TEXT NOT NULL DEFAULT '',
    variant_title     TEXT,
    model_url         TEXT NOT NULL,
    title             TEXT NOT NULL,
    designer          TEXT,
    designer_url      TEXT,
    licence_code      TEXT,
    licence_url       TEXT,
    remote_updated_at TEXT,
    imported_at       TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS library_source_remote
    ON library_source(site, remote_model_id, remote_variant_id);

CREATE TABLE IF NOT EXISTS makerworld_download (
    id         INTEGER PRIMARY KEY NOT NULL,
    account_id INTEGER NOT NULL REFERENCES bambu_account(id) ON DELETE CASCADE,
    day        TEXT NOT NULL,
    design_id  TEXT NOT NULL,
    at         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS makerworld_download_day
    ON makerworld_download(account_id, day);

ALTER TABLE bambu_account ADD COLUMN makerworld_use INTEGER NOT NULL DEFAULT 0;
ALTER TABLE bambu_account ADD COLUMN makerworld_daily_limit INTEGER;
ALTER TABLE bambu_account ADD COLUMN makerworld_blocked_until TEXT;
