-- OctoPrint driver (doc 11): spools assigned in Foreman per printer tool, and the
-- filament evidence recorded on every job.
--
-- printer_spool: the spool loaded in a tool when the printer can't report it and
-- no host plugin holds the selection (filament.identity = "assigned").
CREATE TABLE IF NOT EXISTS printer_spool (
    printer_id  INTEGER NOT NULL REFERENCES printer(id) ON DELETE CASCADE,
    tool        INTEGER NOT NULL,
    spool_id    INTEGER NOT NULL,
    assigned_at TEXT    NOT NULL,
    PRIMARY KEY (printer_id, tool)
);

-- usage_source: filament.usage when the job started (host_live | foreman_progress | …).
-- progress_confirmed: the last progress (0–1) the printer confirmed.
-- outcome_confirmed: finished | failed | unknown (e.g. the connection was lost).
ALTER TABLE job ADD COLUMN usage_source TEXT;
ALTER TABLE job ADD COLUMN progress_confirmed REAL;
ALTER TABLE job ADD COLUMN outcome_confirmed TEXT;
