-- Migration 0031: one slicer key per printer. A key with a printer_id only works on the
-- OctoPrint upload routes and sends the file to that printer; keys without one are as before.
ALTER TABLE api_key ADD COLUMN printer_id INTEGER REFERENCES printer(id) ON DELETE CASCADE;
