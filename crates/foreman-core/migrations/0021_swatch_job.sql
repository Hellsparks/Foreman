-- Migration 0021: swatch jobs (0018 on its branch, renumbered on rebase).
-- job.swatch_filament_id: the Spoolman filament this print is a swatch of (NULL for
--   every other print), read from the file name when the job opens. A job that ends
--   `complete` marks that filament as having a printed swatch.
-- Applied from db.rs MIGRATIONS (this file documents it).

ALTER TABLE job ADD COLUMN swatch_filament_id INTEGER;
