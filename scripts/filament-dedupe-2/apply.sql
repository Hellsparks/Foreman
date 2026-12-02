-- Apply the plan (temp tables from plan.sql) in ONE transaction. Run with sqlite3 -bail:
-- any failed statement or assertion exits before COMMIT, so nothing is written.
.headers on
.mode column

BEGIN IMMEDIATE;

-- Assertions: inserting 0 fails the CHECK, -bail stops, the transaction never commits.
CREATE TEMP TABLE assert_ok (what TEXT, ok INTEGER CHECK (ok = 1));

CREATE TEMP TABLE before_counts AS
SELECT (SELECT count(*) FROM vendor) AS vendors, (SELECT count(*) FROM filament) AS filaments,
       (SELECT count(*) FROM spool) AS spools;
CREATE TEMP TABLE before_spools AS
SELECT s.id, s.used_weight, s.initial_weight, s.spool_weight, COALESCE(s.initial_weight, f.weight) AS start_w
FROM spool s JOIN filament f ON f.id = s.filament_id;

CREATE TEMP TABLE dropped (survivor_id INTEGER, member_id INTEGER, what TEXT, kept TEXT, dropped TEXT);

-- 1. Normalise names / materials / modifiers of the active plan rows.
UPDATE filament
SET name = (SELECT new_name FROM active_plan p WHERE p.id = filament.id),
    material = (SELECT new_material FROM active_plan p WHERE p.id = filament.id)
WHERE id IN (SELECT id FROM active_plan);
INSERT INTO filament_field (filament_id, key, value)
SELECT id, 'material_modifier', json_quote(new_modifier) FROM active_plan WHERE 1
ON CONFLICT (filament_id, key) DO UPDATE SET value = excluded.value;

-- 2. Repoint spools of merged-away filaments (spool ids untouched).
UPDATE spool
SET filament_id = (SELECT survivor_id FROM merge_map WHERE member_id = spool.filament_id)
WHERE filament_id IN (SELECT member_id FROM merge_map);

-- 3. Columns: survivor's value wins; fill only where the survivor has none.
INSERT INTO dropped SELECT survivor_id, member_id, 'column ' || col, sv, mv FROM col_diff WHERE sv IS NOT NULL;
UPDATE filament SET
  price = COALESCE(price, (SELECT a.price FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.price IS NOT NULL ORDER BY a.id LIMIT 1)),
  weight = COALESCE(weight, (SELECT a.weight FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.weight IS NOT NULL ORDER BY a.id LIMIT 1)),
  spool_weight = COALESCE(spool_weight, (SELECT a.spool_weight FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.spool_weight IS NOT NULL ORDER BY a.id LIMIT 1)),
  article_number = COALESCE(article_number, (SELECT a.article_number FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.article_number IS NOT NULL ORDER BY a.id LIMIT 1)),
  comment = COALESCE(comment, (SELECT a.comment FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.comment IS NOT NULL ORDER BY a.id LIMIT 1)),
  settings_extruder_temp = COALESCE(settings_extruder_temp, (SELECT a.settings_extruder_temp FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.settings_extruder_temp IS NOT NULL ORDER BY a.id LIMIT 1)),
  settings_bed_temp = COALESCE(settings_bed_temp, (SELECT a.settings_bed_temp FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.settings_bed_temp IS NOT NULL ORDER BY a.id LIMIT 1)),
  external_id = COALESCE(external_id, (SELECT a.external_id FROM merge_map m JOIN filament a ON a.id = m.member_id WHERE m.survivor_id = filament.id AND a.external_id IS NOT NULL ORDER BY a.id LIMIT 1))
WHERE id IN (SELECT survivor_id FROM merge_map);
-- Colours are kept as the survivor has them (single vs multi colour must stay consistent).
-- density/diameter are NOT NULL, so the survivor always has one.

-- 4. Extra fields: swatch printed wins; other differing values keep the survivor's.
INSERT INTO dropped
SELECT m.survivor_id, m.member_id, 'extra ' || mf.key, sf.value, mf.value
FROM merge_map m
JOIN filament_field mf ON mf.filament_id = m.member_id
JOIN filament_field sf ON sf.filament_id = m.survivor_id AND sf.key = mf.key
WHERE sf.value != mf.value AND mf.key NOT IN ('swatch', 'material_modifier');
UPDATE filament_field SET value = 'true'
WHERE key = 'swatch' AND value != 'true' AND filament_id IN (
  SELECT m.survivor_id FROM merge_map m
  JOIN filament_field mf ON mf.filament_id = m.member_id AND mf.key = 'swatch' AND mf.value = 'true');
INSERT OR IGNORE INTO filament_field (filament_id, key, value)
SELECT m.survivor_id, mf.key, mf.value
FROM merge_map m JOIN filament_field mf ON mf.filament_id = m.member_id
ORDER BY mf.filament_id;

-- 5. Delete the merged-away filaments.
DELETE FROM filament_field WHERE filament_id IN (SELECT member_id FROM merge_map);
DELETE FROM filament WHERE id IN (SELECT member_id FROM merge_map);

-- 6. Checks (inside the transaction).
INSERT INTO assert_ok SELECT 'same spool ids, same filament weights, same used weights',
  (SELECT count(*) FROM spool) = (SELECT count(*) FROM before_spools)
  AND NOT EXISTS (
    SELECT 1 FROM before_spools b
    LEFT JOIN spool s ON s.id = b.id
    LEFT JOIN filament f ON f.id = s.filament_id
    WHERE s.id IS NULL OR f.id IS NULL
       OR s.used_weight IS NOT b.used_weight
       OR s.initial_weight IS NOT b.initial_weight
       OR s.spool_weight IS NOT b.spool_weight
       OR COALESCE(s.initial_weight, f.weight) IS NOT b.start_w);
INSERT INTO assert_ok SELECT 'filaments = before - merged',
  (SELECT count(*) FROM filament) = (SELECT filaments FROM before_counts) - (SELECT count(*) FROM merge_map);
INSERT INTO assert_ok SELECT 'vendors unchanged',
  (SELECT count(*) FROM vendor) = (SELECT vendors FROM before_counts);
INSERT INTO assert_ok SELECT 'survivors kept their ids',
  NOT EXISTS (SELECT 1 FROM merge_map m LEFT JOIN filament f ON f.id = m.survivor_id WHERE f.id IS NULL);
INSERT INTO assert_ok SELECT 'no orphan extra fields',
  NOT EXISTS (SELECT 1 FROM filament_field ff LEFT JOIN filament f ON f.id = ff.filament_id WHERE f.id IS NULL);
INSERT INTO assert_ok SELECT 'foreign_key_check empty',
  NOT EXISTS (SELECT 1 FROM pragma_foreign_key_check);

COMMIT;

.print
.print === Applied. Checks:
SELECT what, 'ok' AS result FROM assert_ok;

.print
.print === Counts before -> after
SELECT b.vendors || ' -> ' || (SELECT count(*) FROM vendor) AS vendors,
       b.filaments || ' -> ' || (SELECT count(*) FROM filament) AS filaments,
       b.spools || ' -> ' || (SELECT count(*) FROM spool) AS spools
FROM before_counts b;

.print
.print === Spool weight totals before -> after (g)
SELECT (SELECT round(sum(start_w), 2) FROM before_spools) || ' -> '
         || (SELECT round(sum(COALESCE(s.initial_weight, f.weight)), 2) FROM spool s JOIN filament f ON f.id = s.filament_id) AS start_weight,
       (SELECT round(sum(used_weight), 2) FROM before_spools) || ' -> '
         || (SELECT round(sum(used_weight), 2) FROM spool) AS used_weight,
       (SELECT round(sum(start_w - used_weight), 2) FROM before_spools) || ' -> '
         || (SELECT round(sum(COALESCE(s.initial_weight, f.weight) - s.used_weight), 2) FROM spool s JOIN filament f ON f.id = s.filament_id) AS remaining;

.print
.print === Dropped values (survivor's kept)
SELECT * FROM dropped;
SELECT count(*) AS dropped_values FROM dropped;

.print
.print === Survivors now
SELECT f.id, v.name AS vendor, f.name, f.material,
       (SELECT group_concat(key || '=' || substr(value, 1, 24), ' | ') FROM filament_field ff WHERE ff.filament_id = f.id) AS extra,
       (SELECT count(*) FROM spool s WHERE s.filament_id = f.id) AS spools
FROM filament f LEFT JOIN vendor v ON v.id = f.vendor_id
WHERE f.id IN (SELECT survivor_id FROM merge_map) ORDER BY f.id;
