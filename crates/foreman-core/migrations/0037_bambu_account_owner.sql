-- Migration 0037: personal Bambu accounts (doc 24, per-user MakerWorld).
--
-- bambu_account.user_id: NULL = shared (Settings → Integrations, PrinterManage; the
--   only accounts printers use); set = that person's own account (My account), used
--   only for their MakerWorld imports and their own MakerWorld lists. Removing the
--   person removes their account and its token.
-- The setting `models_web.makerworld_shared_fallback` (default on) lets people with no
--   account of their own import with the shared one; it lives in `setting`, no row here.

ALTER TABLE bambu_account ADD COLUMN user_id INTEGER REFERENCES user(id) ON DELETE CASCADE;
CREATE INDEX IF NOT EXISTS bambu_account_user ON bambu_account (user_id);
