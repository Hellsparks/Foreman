#!/usr/bin/env bash
# Does every page, menu, sheet and dialog follow the skin? Opens them all on desktop and
# phone, on a throwaway server with made-up data (its own port and data dir under
# .dev-logs/scratch, drivers off, so no real printer is ever contacted).
#
#   bash scripts/theme-crawl.sh                 (after building the server and frontend/dist)
#   SKIN=builtin:orca MODE=light bash scripts/theme-crawl.sh
#   (the plain look, SKIN=none, is square on purpose: every frame is listed)
#   ONLY=/filament VIEW=phone bash scripts/theme-crawl.sh
#
# Output: PASS/FAIL lines; screenshots + report.json in .dev-logs/theme-crawl/.
set -u
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/target/debug/foreman-server"
PORT="${PORT:-9197}"
# Per port, so a light and a dark run can go side by side (PORT=9198 MODE=light …).
DATA="$ROOT/.dev-logs/scratch/theme-crawl-$PORT"
LOG="$ROOT/.dev-logs/theme-crawl-server-$PORT.log"

[ -x "$BIN" ] || { echo "FAIL $BIN not built (cargo build -p foreman-server)"; exit 1; }
[ -f "$ROOT/frontend/dist/index.html" ] || { echo "FAIL frontend/dist missing (npm --prefix frontend run build)"; exit 1; }
if curl -s --max-time 2 -o /dev/null "http://127.0.0.1:$PORT/"; then echo "FAIL port $PORT is busy"; exit 1; fi

rm -rf "$DATA"
mkdir -p "$DATA"
# SPOOLMAN_DIR_DATA and the config file too: without them the server would use this
# machine's own spool database and settings.
FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 FOREMAN__DATA_DIR="$DATA" FOREMAN__DRIVERS_ENABLED=false \
  FOREMAN_CONFIG_FILE="$DATA/config.toml" XDG_DATA_HOME="$DATA/xdg" SPOOLMAN_DIR_DATA="$DATA/spoolman" \
  SPOOLMAN_DB_TYPE=sqlite "$BIN" >"$LOG" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null; wait $PID 2>/dev/null' EXIT

for _ in $(seq 1 120); do
  curl -sf --max-time 2 "http://127.0.0.1:$PORT/api/health" >/dev/null && break
  kill -0 $PID 2>/dev/null || { echo "FAIL server exited, see $LOG"; exit 1; }
  sleep 0.5
done
CODE="$(sed -e 's/\x1b\[[0-9;]*m//g' "$LOG" | grep -o 'Setup code: [^ ]*' | head -1 | cut -d' ' -f3)"
[ -n "$CODE" ] || { echo "FAIL no setup code in $LOG"; exit 1; }

BASE="http://127.0.0.1:$PORT" SETUP_CODE="$CODE" node "${CRAWL:-$ROOT/scripts/theme-crawl.cjs}"
