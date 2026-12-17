-- Migration 0033: slicing with the OrcaSlicer CLI (docs/slicer.md).
-- slicer_printer: which Orca presets a printer slices with, per nozzle size (mm,
--   rounded to 0.01). Preset names are Orca's (system, imported or Foreman's own);
--   allowed_processes_json is a JSON array of process names (empty = every process
--   that fits the machine).
-- slicer_last_nozzle: the nozzle a printer was last sliced for (the default when
--   the printer itself reports none).
-- slice_output: what a saved sliced file was made from. sources_json lists the
--   models (Library entry ids or file names, copies, ground face); settings_json
--   holds the presets, filaments and overrides used.
CREATE TABLE IF NOT EXISTS slicer_printer (
    printer_id             INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    nozzle                 REAL    NOT NULL,
    machine_preset         TEXT    NOT NULL,
    default_process        TEXT,
    allowed_processes_json TEXT    NOT NULL DEFAULT '[]',
    swatch_process         TEXT,
    updated_at             TEXT    NOT NULL,
    PRIMARY KEY (printer_id, nozzle)
);

CREATE TABLE IF NOT EXISTS slicer_last_nozzle (
    printer_id INTEGER PRIMARY KEY NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    nozzle     REAL    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS slice_output (
    entry_id      INTEGER PRIMARY KEY NOT NULL REFERENCES library_entry(id) ON DELETE CASCADE,
    printer_id    INTEGER REFERENCES printer(id) ON DELETE SET NULL,
    sources_json  TEXT    NOT NULL,
    settings_json TEXT    NOT NULL,
    created_at    TEXT    NOT NULL
);
