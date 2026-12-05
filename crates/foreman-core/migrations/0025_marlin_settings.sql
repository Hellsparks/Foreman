-- Marlin over TCP driver: what Marlin can't report about itself, set when the
-- printer is added (model preset, bed size, nozzle), and how Foreman prints on it
-- (stream line by line, or start files on its SD card), plus the G-code Foreman
-- sends on pause / resume / cancel of a streamed print. JSON (MarlinSettings);
-- NULL for every other printer type.
ALTER TABLE printer ADD COLUMN marlin_settings TEXT;
