-- Migration 0035: people, roles and the audit trail (doc 22, phase 1).
-- 0033 and 0034 are taken by the slicer branch (PR #107).
--
-- user: one row per person. role is a preset id (owner/admin/operator/viewer);
--   exactly one owner (partial unique index). password_hash is an Argon2id PHC
--   string. expires_at / disabled_at are RFC 3339; either set and passed = no access.
-- The single admin (admin_user row 1) becomes the owner with the same id, name and
-- password. admin_user stays (read-only for one release, for downgrades).
-- auth_session / api_key gain user_id; every existing row belongs to the owner.
-- user_link: invite and password-reset links (48 h, single use, token stored as
--   SHA-256). An invite carries the new person's profile; the user row is made when
--   the link is redeemed. A reset link points at an existing user.
-- audit_event: who did what. user_id has no foreign key so rows outlive deleted
--   people; username is copied at write time.

CREATE TABLE IF NOT EXISTS user (
    id                   INTEGER PRIMARY KEY NOT NULL,
    username             TEXT    NOT NULL COLLATE NOCASE UNIQUE,
    display_name         TEXT    NOT NULL DEFAULT '',
    password_hash        TEXT    NOT NULL,
    role                 TEXT    NOT NULL
                         CHECK (role IN ('owner', 'admin', 'operator', 'viewer')),
    all_printers         INTEGER NOT NULL DEFAULT 1,
    expires_at           TEXT,
    disabled_at          TEXT,
    must_change_password INTEGER NOT NULL DEFAULT 0,
    created_by           INTEGER REFERENCES user(id) ON DELETE SET NULL,
    created_at           TEXT    NOT NULL,
    last_seen_at         TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_user_one_owner ON user (role) WHERE role = 'owner';

INSERT INTO user (id, username, display_name, password_hash, role, created_at)
SELECT id, username, username, password_hash, 'owner', created_at
FROM admin_user WHERE id = 1;

ALTER TABLE auth_session ADD COLUMN user_id INTEGER REFERENCES user(id) ON DELETE CASCADE;
ALTER TABLE api_key ADD COLUMN user_id INTEGER REFERENCES user(id) ON DELETE CASCADE;
UPDATE auth_session SET user_id = 1 WHERE EXISTS (SELECT 1 FROM user WHERE id = 1);
UPDATE api_key SET user_id = 1 WHERE EXISTS (SELECT 1 FROM user WHERE id = 1);

CREATE TABLE IF NOT EXISTS user_link (
    id            INTEGER PRIMARY KEY NOT NULL,
    kind          TEXT    NOT NULL CHECK (kind IN ('invite', 'reset')),
    token_hash    TEXT    NOT NULL UNIQUE,
    user_id       INTEGER REFERENCES user(id) ON DELETE CASCADE,
    display_name  TEXT    NOT NULL DEFAULT '',
    role          TEXT,
    all_printers  INTEGER NOT NULL DEFAULT 1,
    access_ends   TEXT,
    created_by    INTEGER REFERENCES user(id) ON DELETE SET NULL,
    created_at    TEXT    NOT NULL,
    expires_at    INTEGER NOT NULL,  -- unix seconds
    used_at       TEXT
);

CREATE TABLE IF NOT EXISTS audit_event (
    id        INTEGER PRIMARY KEY NOT NULL,
    at        TEXT    NOT NULL,
    user_id   INTEGER,
    username  TEXT,
    via       TEXT    NOT NULL,
    action    TEXT    NOT NULL,
    target    TEXT,
    summary   TEXT    NOT NULL DEFAULT '',
    ip        TEXT
);
CREATE INDEX IF NOT EXISTS ix_audit_event_at ON audit_event (at);
CREATE INDEX IF NOT EXISTS ix_audit_event_user ON audit_event (user_id, at);
