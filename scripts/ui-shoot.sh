#!/usr/bin/env bash
# Headless UI check: start the built server, run one Playwright script, stop it.
#
#   bash scripts/ui-shoot.sh <script.cjs>
#
# Build first (`cargo check-all` builds the server and the frontend it serves).
# The script gets BASE (http://127.0.0.1:9090) in its environment and must be
# read-only against real printers. Output: .dev-logs/ui-shoot.log + whatever the
# script writes.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
source "$ROOT/scripts/lib-nice.sh"
LOGS="$ROOT/.dev-logs"
PORT="${FOREMAN__PORT:-9090}"
BASE="http://127.0.0.1:$PORT"
BIN="$ROOT/target/debug/foreman-server"
SCRIPT="${1:?usage: scripts/ui-shoot.sh <script.cjs>}"
mkdir -p "$LOGS"

[ -x "$BIN" ] || { echo "error: $BIN not built (run cargo check-all)"; exit 1; }

# Free the port (only our own server binary is expected there).
for p in $(ss -ltnpH "sport = :$PORT" 2>/dev/null | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u); do
  echo "stopping pid $p on :$PORT ($(readlink "/proc/$p/exe" 2>/dev/null))"
  kill "$p" 2>/dev/null
done
sleep 0.5

"$BIN" >"$LOGS/ui-shoot-server.log" 2>&1 &
PID=$!
trap 'kill "$PID" 2>/dev/null; wait "$PID" 2>/dev/null' EXIT

for _ in $(seq 1 120); do
  kill -0 "$PID" 2>/dev/null || { echo "error: server exited (see .dev-logs/ui-shoot-server.log)"; exit 1; }
  curl -sf --max-time 2 "$BASE/api/health" >/dev/null 2>&1 && break
  sleep 0.5
done
echo "health: $(curl -sf --max-time 2 "$BASE/api/health")"

BASE="$BASE" "${NICE[@]}" node "$SCRIPT" 2>&1 | tee "$LOGS/ui-shoot.log"
rc=${PIPESTATUS[0]}
echo "ui-shoot: script exit $rc; server stopped"
exit "$rc"
