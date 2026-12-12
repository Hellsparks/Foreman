-- Bambu LAN control by proof (docs/12): the firmware the printer reported, and the
-- owner's "LAN Developer Mode" tick. Control is allowed only below the printer
-- series' authorization cutoff, or with the tick.
ALTER TABLE printer ADD COLUMN bambu_firmware TEXT;
ALTER TABLE printer ADD COLUMN lan_developer_mode INTEGER NOT NULL DEFAULT 0;
-- The bed type a 3MF was sliced for (Bambu `curr_bed_type`).
ALTER TABLE file_meta ADD COLUMN bed_type TEXT;
