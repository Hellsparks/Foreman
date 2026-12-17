-- Migration 0038: the MakerWorld default account (doc 24 W6a), data only.
--
-- An admin designates one Bambu account (a shared one, or their own as an opt-in) that
-- people without their own account import from MakerWorld with. It is the setting
-- `models_web.makerworld_default` (an account id). It replaces the switch
-- `models_web.makerworld_shared_fallback` (0037, default on).
--
-- Keep what already worked: unless the switch was turned off, the default becomes the
-- shared account marked "Use for MakerWorld", else the first signed-in shared account
-- (the one downloads used until now). The shared accounts' makerworld_use flag mirrors
-- the default from here on.

INSERT OR REPLACE INTO setting (key, value, updated_at)
SELECT 'models_web.makerworld_default', CAST(id AS TEXT), strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
FROM bambu_account
WHERE user_id IS NULL
  AND (makerworld_use = 1 OR (token IS NOT NULL AND token_rejected_at IS NULL))
  AND COALESCE(
        (SELECT value FROM setting WHERE key = 'models_web.makerworld_shared_fallback'),
        '1') <> '0'
ORDER BY makerworld_use DESC, id
LIMIT 1;

UPDATE bambu_account
SET makerworld_use = IFNULL(
      CAST(id AS TEXT) = (SELECT value FROM setting WHERE key = 'models_web.makerworld_default'),
      0)
WHERE user_id IS NULL;

DELETE FROM setting WHERE key = 'models_web.makerworld_shared_fallback';
