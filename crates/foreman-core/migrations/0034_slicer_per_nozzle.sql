-- Migration 0034: slicing profiles per nozzle size (docs/slicer.md).
-- slicer_printer is keyed by (printer, nozzle size in mm, rounded to 0.01); a row
-- from 0033 without a nozzle becomes the 0.4 mm one. Rebuilt by copy, so a
-- database that already has the per-nozzle shape keeps its rows unchanged.
-- slicer_last_nozzle: the nozzle a printer was last sliced for (the default when
--   the printer itself reports none).
CREATE TABLE slicer_printer_0034 (
    printer_id             INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    nozzle                 REAL    NOT NULL,
    machine_preset         TEXT    NOT NULL,
    default_process        TEXT,
    allowed_processes_json TEXT    NOT NULL DEFAULT '[]',
    swatch_process         TEXT,
    updated_at             TEXT    NOT NULL,
    PRIMARY KEY (printer_id, nozzle)
);

INSERT OR IGNORE INTO slicer_printer_0034
    (printer_id, nozzle, machine_preset, default_process, allowed_processes_json,
     swatch_process, updated_at)
SELECT printer_id, ROUND(COALESCE(nozzle, 0.4), 2), machine_preset, default_process,
       allowed_processes_json, swatch_process, updated_at
FROM slicer_printer;

DROP TABLE slicer_printer;
ALTER TABLE slicer_printer_0034 RENAME TO slicer_printer;

CREATE TABLE IF NOT EXISTS slicer_last_nozzle (
    printer_id INTEGER PRIMARY KEY NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    nozzle     REAL    NOT NULL,
    updated_at TEXT    NOT NULL
);
