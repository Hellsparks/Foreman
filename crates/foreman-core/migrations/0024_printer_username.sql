-- PrusaLink driver: the HTTP Digest login's user name (Prusa firmware: "maker").
-- The password goes in access_code (the printer's own login secret, as Bambu's
-- access code); an API key, on printers set up that way, in api_key.
ALTER TABLE printer ADD COLUMN username TEXT;
