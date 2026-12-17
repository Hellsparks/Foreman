#!/usr/bin/env bash
# Starts the debug server once on a COPY of a data folder (no drivers, own port),
# waits for /api/health, stops it, and prints the migrations and slicer tables the
# copy ends up with. The real data is never opened.
#   scripts/migration-copy-test.sh .dev-logs/scratch/mig-test
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$(cd "$1" && pwd)"
port="${PORT:-9197}"
FOREMAN__DATA_DIR="$dir" FOREMAN__PORT="$port" FOREMAN__HOST=127.0.0.1 \
  FOREMAN__DRIVERS_ENABLED=false FOREMAN__SPOOLMAN_ENABLED=false \
  "$root/target/debug/foreman-server" >"$dir/server.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null || true' EXIT
ok=""
for _ in $(seq 1 60); do curl -sf -m 1 "http://127.0.0.1:$port/api/health" >/dev/null && ok=1 && break; sleep 0.5; done
[ -n "$ok" ] && echo "PASS  server started on the copy" || { echo "FAIL  server did not start"; grep -iE "error|panic" "$dir/server.log" | head -5; }
sqlite3 -readonly "$dir/foreman.db" "select id from schema_migrations order by id desc limit 3"
sqlite3 -readonly "$dir/foreman.db" ".schema slicer_printer" ".schema slicer_last_nozzle"
