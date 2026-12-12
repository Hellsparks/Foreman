-- Foreman Connect: a Prusa printer talks to Foreman as its Connect server.
-- SHA-256 of the token the printer sends (the token itself is not stored).
ALTER TABLE printer ADD COLUMN connect_token_hash TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS printer_connect_token_hash ON printer (connect_token_hash)
    WHERE connect_token_hash IS NOT NULL;
