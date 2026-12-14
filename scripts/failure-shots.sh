#!/usr/bin/env bash
# Failure statistics in a browser: a copy of an e2e-sim run's data, plus 30 days of
# made-up jobs so the chart has something to show, on a scratch server. Prints
# PASS/FAIL, takes failures-desk.png and failures-phone.png, always stops the server.
#   bash scripts/failure-shots.sh .dev-logs/scratch/e2e-sim-<time> [out-dir]
set -u
ROOT="$(git rev-parse --show-toplevel)"
SRC="${1:?usage: failure-shots.sh E2E_RUN_DIR [OUT_DIR]}"
OUT="$(realpath -m "${2:-$ROOT/.dev-logs/scratch}")"
PORT="${E2E_PORT:-9191}"
BASE="http://127.0.0.1:$PORT"
RUN="$ROOT/.dev-logs/scratch/failure-shots-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN" "$OUT"
cp -r "$SRC/data" "$SRC/spoolman" "$RUN/"
export FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT=$((PORT + 1))
curl -s -m 1 "$BASE/api/health" >/dev/null && { echo "FAIL  port $PORT in use"; exit 1; }

# Made-up history: Sim (the run's printer) and a second, unreachable demo printer.
sqlite3 "$RUN/data/foreman.db" <<'SQL' || { echo "FAIL  seed"; exit 1; }
INSERT INTO printer (id, name, firmware, tags, sort_order, created_at, updated_at)
  VALUES (2, 'Demo V0', 'moonraker', '[]', 1, 'x', 'x');
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 70),
  j AS (
    SELECT i, 1 + i % 2 AS printer, (i * 11) % 29 + 1 AS ago,
      CASE i % 3 WHEN 0 THEN 'PETG' WHEN 1 THEN 'PLA' ELSE 'ABS' END AS material,
      (i % 7 = 0 OR i % 11 = 0 OR (i % 3 = 2 AND i % 5 = 0)) AS failed
    FROM n)
INSERT INTO job (printer_id, printer_name, file_name, started_at, ended_at, duration_secs,
    end_state, outcome, fail_category, material, tools_json)
SELECT printer, CASE printer WHEN 1 THEN 'Sim' ELSE 'Demo V0' END, 'demo-' || i || '.gcode',
    strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now', '-' || ago || ' days'),
    strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now', '-' || ago || ' days', '+2 hours'), 7200,
    'complete', CASE WHEN failed THEN 'failed' ELSE 'good' END,
    CASE WHEN failed THEN CASE i % 5 WHEN 0 THEN 'adhesion' WHEN 1 THEN 'under_extrusion'
      WHEN 2 THEN 'spaghetti' WHEN 3 THEN 'adhesion' ELSE 'layer_shift' END END,
    material,
    json_array(json_object('index', 0, 'material', material, 'grams_used', 20.0,
      'grams_planned', 20.0, 'grams_deducted', 0.0, 'spool_id', CASE material WHEN 'PLA' THEN 1 END))
FROM j;
SQL

setsid "$BIN" >"$RUN/server.log" 2>&1 </dev/null &
server_pid=$!
trap 'kill "$server_pid" 2>/dev/null' EXIT
for _ in $(seq 1 120); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done
token="$("$BIN" dev-token)" || { echo "FAIL  dev-token"; exit 1; }
BASE="$BASE" TOKEN="$token" OUT="$OUT" node "$ROOT/scripts/failure-shots.cjs"
