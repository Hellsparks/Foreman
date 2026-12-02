-- Filament dedupe, part 2: the 14 filaments session 27b left unmerged because import #4
-- baked the modifier into `material` (or `name`). Shared by report.sql and apply.sql.
--
-- plan: one row per filament to normalise. `flag` set = unclear whether the modifier is a
-- modifier or a different material: such rows are left alone unless their id is in
-- `approve_flagged` (filled by the runner from its --approve list).

CREATE TEMP TABLE plan (
  id           INTEGER PRIMARY KEY,
  new_name     TEXT NOT NULL,
  new_material TEXT NOT NULL,
  new_modifier TEXT NOT NULL,
  flag         TEXT
);
INSERT INTO plan VALUES
  (280, 'Galaxy Blue',         'PLA',  'Glitter', NULL),
  (281, 'Galaxy Purple',       'PLA',  'Glitter', NULL),
  (283, 'White',               'PETG', 'Matte',   NULL),
  (236, 'Silver',              'PETG', 'HF',      NULL),
  (237, 'Taro Purple',         'PETG', 'HF',      NULL),
  (234, 'White',               'TPU',  '95A',     NULL),
  (235, 'Transparent',         'TPU',  '95A',     NULL),
  (288, 'Black',               'TPU',  '95A',     NULL),
  (282, 'Black',               'TPU',  '95A',     NULL),
  (239, 'Blue Green',          'PLA',  'BiColor', NULL),
  (240, 'Blue Red',            'PLA',  'BiColor', NULL),
  (241, 'Bicolor White Brown', 'PLA',  'BiColor', NULL),
  (279, 'Aluminium',           'PLA',  'AF',
   'AF = aluminium-filled: a metal-filled composite; its twin #63 says modifier "Metal"'),
  (227, 'Black',               'ASA',  'GF',
   'GF = glass-fibre filled (like CF): a different material? twins #11/#83 already store ASA + GF');

-- Filled by the runner: flagged ids the owner approved.
CREATE TEMP TABLE approve_flagged (id INTEGER PRIMARY KEY);

-- Every filament with its normalised identity (plan rows that are active use the new values).
CREATE TEMP VIEW active_plan AS
  SELECT * FROM plan WHERE flag IS NULL OR id IN (SELECT id FROM approve_flagged);

CREATE TEMP VIEW norm AS
SELECT f.id, f.vendor_id, f.registered,
       f.name AS cur_name, f.material AS cur_material,
       json_extract(mm.value, '$') AS cur_modifier,
       COALESCE(p.new_name, f.name) AS name,
       COALESCE(p.new_material, f.material) AS material,
       COALESCE(p.new_modifier, json_extract(mm.value, '$')) AS modifier,
       upper(COALESCE(f.color_hex, '')) AS hex,
       upper(COALESCE(f.multi_color_hexes, '')) AS multi,
       (SELECT count(*) FROM spool s WHERE s.filament_id = f.id) AS spools
FROM filament f
LEFT JOIN active_plan p ON p.id = f.id
LEFT JOIN filament_field mm ON mm.filament_id = f.id AND mm.key = 'material_modifier';

-- Merge groups: filaments with the same vendor, name, material, modifier and colours,
-- where at least one member is an active plan row. Survivor: most spools, then oldest
-- (registered, then id).
CREATE TEMP TABLE grp AS
SELECT n.*,
       n.vendor_id || '|' || n.name || '|' || n.material || '|' || COALESCE(n.modifier, '')
         || '|' || n.hex || '|' || n.multi AS gkey
FROM norm n;

CREATE TEMP TABLE merge_map AS
WITH keys AS (
  SELECT DISTINCT gkey FROM grp WHERE id IN (SELECT id FROM active_plan)
),
ranked AS (
  SELECT g.id, g.gkey,
         row_number() OVER (PARTITION BY g.gkey ORDER BY g.spools DESC, g.registered, g.id) AS rk
  FROM grp g JOIN keys k ON k.gkey = g.gkey
)
SELECT r.id AS member_id, s.id AS survivor_id
FROM ranked r JOIN ranked s ON s.gkey = r.gkey AND s.rk = 1
WHERE r.rk > 1;

-- Filament columns where a merged-away member has a value the survivor lacks (filled)
-- or differs from (survivor kept, member value reported as dropped). Name, material
-- and registered are excluded: they are what the merge is about.
CREATE TEMP TABLE col_diff AS
WITH pairs AS (
  SELECT m.member_id, m.survivor_id, a.*, b.price AS s_price, b.density AS s_density,
         b.diameter AS s_diameter, b.weight AS s_weight, b.spool_weight AS s_spool_weight,
         b.article_number AS s_article_number, b.comment AS s_comment,
         b.settings_extruder_temp AS s_et, b.settings_bed_temp AS s_bt,
         b.color_hex AS s_color_hex, b.external_id AS s_external_id,
         b.multi_color_hexes AS s_mch, b.multi_color_direction AS s_mcd
  FROM merge_map m JOIN filament a ON a.id = m.member_id JOIN filament b ON b.id = m.survivor_id
),
cols (member_id, survivor_id, col, mv, sv) AS (
            SELECT member_id, survivor_id, 'price', price, s_price FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'density', density, s_density FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'diameter', diameter, s_diameter FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'weight', weight, s_weight FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'spool_weight', spool_weight, s_spool_weight FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'article_number', article_number, s_article_number FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'comment', comment, s_comment FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'settings_extruder_temp', settings_extruder_temp, s_et FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'settings_bed_temp', settings_bed_temp, s_bt FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'color_hex', upper(color_hex), upper(s_color_hex) FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'external_id', external_id, s_external_id FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'multi_color_hexes', upper(multi_color_hexes), upper(s_mch) FROM pairs
  UNION ALL SELECT member_id, survivor_id, 'multi_color_direction', multi_color_direction, s_mcd FROM pairs
)
SELECT member_id, survivor_id, col, CAST(mv AS TEXT) AS mv, CAST(sv AS TEXT) AS sv
FROM cols WHERE mv IS NOT NULL AND (sv IS NULL OR sv != mv);
