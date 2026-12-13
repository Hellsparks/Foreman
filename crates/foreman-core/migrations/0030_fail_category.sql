-- Failure taxonomy: `fail_category` is what kind of failure a job was (NULL = not
-- given). `fail_reason` stays as it was, a free-text note.
-- Backfill maps existing reasons; the order and words match `FailCategory::classify`.
ALTER TABLE job ADD COLUMN fail_category TEXT;

UPDATE job SET fail_category = CASE
    WHEN lower(fail_reason) LIKE '%spaghetti%' THEN 'spaghetti'
    WHEN lower(fail_reason) LIKE '%layer shift%'
      OR lower(fail_reason) LIKE '%layershift%'
      OR lower(fail_reason) LIKE '%shifted%' THEN 'layer_shift'
    WHEN lower(fail_reason) LIKE '%clog%'
      OR lower(fail_reason) LIKE '%under-extru%'
      OR lower(fail_reason) LIKE '%underextru%'
      OR lower(fail_reason) LIKE '%under extru%'
      OR lower(fail_reason) LIKE '%jam%' THEN 'under_extrusion'
    WHEN lower(fail_reason) LIKE '%runout%'
      OR lower(fail_reason) LIKE '%run out%'
      OR lower(fail_reason) LIKE '%ran out%'
      OR lower(fail_reason) LIKE '%tangle%' THEN 'filament'
    WHEN lower(fail_reason) LIKE '%power%'
      OR lower(fail_reason) LIKE '%connection%'
      OR lower(fail_reason) LIKE '%disconnect%'
      OR lower(fail_reason) LIKE '%offline%'
      OR lower(fail_reason) LIKE '%network%' THEN 'power_connection'
    WHEN lower(fail_reason) LIKE '%cancel%'
      OR lower(fail_reason) LIKE '%abort%' THEN 'user_cancel'
    WHEN lower(fail_reason) LIKE '%warp%'
      OR lower(fail_reason) LIKE '%curl%' THEN 'warping'
    WHEN lower(fail_reason) LIKE '%adhesion%'
      OR lower(fail_reason) LIKE '%detach%'
      OR lower(fail_reason) LIKE '%came off%'
      OR lower(fail_reason) LIKE '%first layer%' THEN 'adhesion'
    ELSE 'other'
END
WHERE outcome = 'failed' AND trim(COALESCE(fail_reason, '')) != '';
