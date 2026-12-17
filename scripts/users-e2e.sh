#!/usr/bin/env bash
# People and permissions (doc 22) end to end in a headless browser, on a throwaway
# server: its own port and data dir under .dev-logs/scratch, no printers, no Spoolman.
#
#   bash scripts/users-e2e.sh            (after `cargo check-all`: uses its debug build and frontend/dist)
#
# Output: PASS/FAIL lines, screenshots in .dev-logs/users-ui/. The server is stopped at the end.
set -u
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/target/debug/foreman-server"
PORT="${PORT:-9196}"
DATA="$ROOT/.dev-logs/scratch/users-e2e"
LOG="$ROOT/.dev-logs/users-e2e-server.log"

[ -x "$BIN" ] || { echo "FAIL $BIN not built (run cargo check-all first)"; exit 1; }
[ -f "$ROOT/frontend/dist/index.html" ] || { echo "FAIL frontend/dist missing (run cargo check-all first)"; exit 1; }
if ss -ltnH "sport = :$PORT" | grep -q .; then echo "FAIL port $PORT is busy"; exit 1; fi

rm -rf "$DATA"
mkdir -p "$DATA"
FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 FOREMAN__DATA_DIR="$DATA" FOREMAN__SPOOLMAN_ENABLED=false \
  FOREMAN__DRIVERS_ENABLED=false "$BIN" >"$LOG" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null; wait $PID 2>/dev/null' EXIT

for _ in $(seq 1 120); do
  curl -sf --max-time 2 "http://127.0.0.1:$PORT/api/health" >/dev/null && break
  kill -0 $PID 2>/dev/null || { echo "FAIL server exited, see $LOG"; exit 1; }
  sleep 0.5
done
CODE="$(sed -e 's/\x1b\[[0-9;]*m//g' "$LOG" | grep -o 'Setup code: [^ ]*' | head -1 | cut -d' ' -f3)"
[ -n "$CODE" ] || { echo "FAIL no setup code in $LOG"; exit 1; }

BASE="http://127.0.0.1:$PORT" SETUP_CODE="$CODE" node "$ROOT/scripts/users-ui.cjs"
