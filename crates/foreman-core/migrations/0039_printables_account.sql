-- Migration 0039: a person's own Printables sign-in (doc 24 W6b).
--
-- One row per person (user_id NULL = the desktop app before people are set up).
-- token: the printables.com sign-in token, sealed with SecretBox; never sent to a
--   browser. Saved from the desktop sign-in window or pasted in My account, after a
--   check call to Printables.
-- expires_at: from the token itself when it says (a JWT `exp`), else NULL.
-- rejected_at: Printables refused it; imports ask for a new sign-in.

CREATE TABLE IF NOT EXISTS printables_account (
    id          INTEGER PRIMARY KEY NOT NULL,
    user_id     INTEGER UNIQUE REFERENCES user(id) ON DELETE CASCADE,
    token       TEXT    NOT NULL,
    expires_at  TEXT,
    rejected_at TEXT,
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);
