-- Watch-only printers never take queued jobs (compat::control_refusal: Bambu is
-- read-only over LAN, cloud-only over Bambu Cloud). Jobs already waiting in a
-- Bambu printer's lane move to the end of the fleet queue, in their lane order.
UPDATE queue_item
SET printer_id = NULL,
    from_fleet = 0,
    position = (
        SELECT COALESCE(MAX(f.position), -1) + 1
        FROM queue_item f
        WHERE f.printer_id IS NULL AND f.status = 'waiting'
    ) + position,
    updated_at = strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now')
WHERE status = 'waiting'
  AND printer_id IN (SELECT id FROM printer WHERE firmware = 'bambu');
