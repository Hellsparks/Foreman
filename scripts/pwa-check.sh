#!/usr/bin/env bash
# Web app (PWA) check, no printers: builds the frontend and server, starts a scratch server
# on 9090 serving a copy of dist, plus vite on 5173, then runs scripts/pwa-check.cjs at 390 px
# (installable, app-shell cache, offline, "Update ready" reload). Always stops what it started.
#   bash scripts/pwa-check.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
source "$ROOT/scripts/lib-nice.sh"
BASE="http://127.0.0.1:9090"
DEV="http://127.0.0.1:5173"
SM_PORT=7913
RUN="$ROOT/.dev-logs/scratch/pwa-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$RUN/data" "$RUN/spoolman"
server_pid=""; vite_pid=""
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1"; }
finish() {
  [[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null
  [[ -n "$vite_pid" ]] && kill -- "-$vite_pid" 2>/dev/null
  echo "logs: $RUN"
}
trap finish EXIT
trap 'exit 130' INT TERM

curl -s -m 1 "$BASE/api/health" >/dev/null && { fail "port 9090 in use"; exit 1; }
curl -s -m 1 "$DEV" >/dev/null && { fail "port 5173 in use"; exit 1; }
"${NICE[@]}" npm --prefix "$ROOT/frontend" run build >"$RUN/build.log" 2>&1 || { fail "frontend build"; exit 1; }
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" >>"$RUN/build.log" 2>&1 || { fail "server build"; exit 1; }
cp -r "$ROOT/frontend/dist" "$RUN/dist"

FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT=9090 FOREMAN__HOST=127.0.0.1 FOREMAN__FRONTEND_DIR="$RUN/dist" \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT="$SM_PORT" \
  setsid "$ROOT/target/debug/foreman-server" >"$RUN/server.log" 2>&1 </dev/null &
server_pid=$!
setsid npm --prefix "$ROOT/frontend" run dev -- --host 127.0.0.1 --port 5173 --strictPort >"$RUN/vite.log" 2>&1 </dev/null &
vite_pid=$!
for _ in $(seq 1 120); do curl -sf -m 1 "$BASE/api/health" >/dev/null && curl -sf -m 1 "$DEV" >/dev/null && break; sleep 0.5; done

setup_code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$setup_code\",\"username\":\"e2e\",\"password\":\"pwa-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] && pass "scratch server and vite up" || { fail "admin setup"; exit 1; }
curl -s -m 10 -o /dev/null -X POST -H "Authorization: Bearer $token" "$BASE/api/setup/skip"

BASE="$BASE" DEV="$DEV" TOKEN="$token" OUT="$ROOT/.dev-logs/pwa-ui" DIST="$RUN/dist" RUN="$RUN" \
  node "$ROOT/scripts/pwa-check.cjs"
