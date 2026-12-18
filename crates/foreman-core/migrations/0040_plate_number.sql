-- Migration 0040: which plate of a multi-plate file a print is (multi-plate slicing).
-- queue_item.plate / project_plate.plate: 1-based plate of a Bambu .gcode.3mf with
-- several plates; NULL = plate 1, as before. Per-plate G-code files need none.
ALTER TABLE queue_item ADD COLUMN plate INTEGER;
ALTER TABLE project_plate ADD COLUMN plate INTEGER;
