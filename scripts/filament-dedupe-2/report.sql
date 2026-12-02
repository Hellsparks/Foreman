-- Dry-run report (reads only; temp tables from plan.sql).
.headers on
.mode column

.print
.print === 1. Normalisation (active rows change; flagged rows are left alone unless approved)
SELECT p.id, v.name AS vendor,
       n.cur_name || ' / ' || n.cur_material
         || COALESCE(' [' || n.cur_modifier || ']', '') AS current_name_material_mod,
       p.new_name || ' / ' || p.new_material || ' + ' || p.new_modifier AS normalised,
       CASE WHEN p.id IN (SELECT id FROM active_plan) THEN 'yes' ELSE 'NO (flagged)' END AS applies,
       COALESCE(p.flag, '') AS flag
FROM plan p JOIN norm n ON n.id = p.id LEFT JOIN vendor v ON v.id = n.vendor_id
ORDER BY vendor, p.new_name, p.id;

.print
.print === 2. Merges (survivor = most spools, then oldest)
SELECT m.survivor_id AS survivor,
       v.name || ' ' || s.name || ' ' || s.material || COALESCE(' ' || s.modifier, '') AS filament,
       s.spools AS surv_spools, substr(s.registered, 1, 16) AS surv_registered,
       group_concat(m.member_id || ' (' || g.spools || ' spools, '
         || substr(g.registered, 1, 16) || ')', ', ') AS merged_away
FROM merge_map m
JOIN grp s ON s.id = m.survivor_id
JOIN grp g ON g.id = m.member_id
LEFT JOIN vendor v ON v.id = s.vendor_id
GROUP BY m.survivor_id ORDER BY v.name, s.name;

.print
.print === 3. Flagged rows: what they would merge with if approved
SELECT p.id, v.name || ' ' || p.new_name || ' ' || p.new_material || ' + ' || p.new_modifier AS if_normalised,
       (SELECT group_concat(n2.id || ' (' || n2.spools || ' spools)', ', ')
        FROM norm n2
        WHERE n2.vendor_id = n.vendor_id AND n2.name = p.new_name
          AND n2.material = p.new_material AND n2.id != p.id
          AND upper(COALESCE((SELECT color_hex FROM filament WHERE id = n2.id), ''))
              = n.hex) AS twins,
       (SELECT n2.cur_modifier FROM norm n2 WHERE n2.vendor_id = n.vendor_id
          AND n2.name = p.new_name AND n2.material = p.new_material AND n2.id != p.id
          LIMIT 1) AS twin_modifier
FROM plan p JOIN norm n ON n.id = p.id LEFT JOIN vendor v ON v.id = n.vendor_id
WHERE p.id NOT IN (SELECT id FROM active_plan);

.print
.print === 4. Column differences inside merge groups (survivor value kept; empty = none)
SELECT survivor_id, member_id, col,
       COALESCE(sv, '(none)') AS survivor_value, mv AS member_value,
       CASE WHEN sv IS NULL THEN 'fill from member' ELSE 'DROPPED member value' END AS action
FROM col_diff ORDER BY survivor_id, member_id, col;

.print
.print === 5. Extra fields of merged-away filaments (swatch: printed wins)
SELECT m.survivor_id, m.member_id, mf.key,
       COALESCE(sf.value, '(none)') AS survivor_value, mf.value AS member_value,
       CASE
         WHEN sf.value IS NULL THEN 'carry over'
         WHEN sf.value = mf.value THEN 'same'
         WHEN mf.key = 'swatch' AND mf.value = 'true' THEN 'set printed (member printed)'
         ELSE 'DROPPED member value'
       END AS action
FROM merge_map m
JOIN filament_field mf ON mf.filament_id = m.member_id
LEFT JOIN filament_field sf ON sf.filament_id = m.survivor_id AND sf.key = mf.key
WHERE mf.key != 'material_modifier'
ORDER BY m.survivor_id, m.member_id, mf.key;

.print
.print === 6. Spools to repoint (spool ids unchanged)
SELECT s.id AS spool_id, s.filament_id AS from_filament, m.survivor_id AS to_filament
FROM spool s JOIN merge_map m ON m.member_id = s.filament_id;

.print
.print === 7. Counts now -> after
SELECT (SELECT count(*) FROM vendor) AS vendors,
       (SELECT count(*) FROM filament) AS filaments_now,
       (SELECT count(*) FROM filament) - (SELECT count(*) FROM merge_map) AS filaments_after,
       (SELECT count(*) FROM spool) AS spools;
