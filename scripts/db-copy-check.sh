#!/usr/bin/env bash
# Run the current debug build against a COPY of a Foreman data dir, N times, and show
# what the Foreman DB migration runner did. The source dir is only read.
#
#   scripts/db-copy-check.sh [source_data_dir] [runs]
#
# Default source: ~/.local/share/foreman. The copy lives in .dev-logs/scratch/copydata
# (gitignored), is replaced on every run, and is served on port 9191 with drivers off,
# so no printer is contacted. Build first: cargo build -p foreman-server.
set -euo pipefail

src="${1:-$HOME/.local/share/foreman}"
runs="${2:-3}"
root="$(cd "$(dirname "$0")/.." && pwd)"
scratch="$root/.dev-logs/scratch"
copy="$scratch/copydata"
bin="$root/target/debug/foreman-server"
port=9191

[ -f "$src/foreman.db" ] || { echo "no foreman.db in $src" >&2; exit 1; }
[ -x "$bin" ] || { echo "build first: cargo build -p foreman-server" >&2; exit 1; }
if [ -e "$src/foreman.db-wal" ] && [ -s "$src/foreman.db-wal" ]; then
  echo "WARNING: $src/foreman.db-wal is not empty (a server may be running on it)" >&2
fi

rm -rf "$copy"
mkdir -p "$copy"
for f in foreman.db secret.key spoolman.db library fonts; do
  [ -e "$src/$f" ] && cp -a "$src/$f" "$copy/"
done

q() { sqlite3 -readonly "$copy/foreman.db" "$1"; }

echo "copy before: user_version=$(q 'PRAGMA user_version')" \
     "schema_migrations=$(q "SELECT count(*) FROM sqlite_master WHERE name='schema_migrations'")"

for i in $(seq 1 "$runs"); do
  log="$scratch/copy-run$i.log"
  FOREMAN_CONFIG_FILE="$scratch/no-config.toml" FOREMAN__DATA_DIR="$copy" \
    FOREMAN__PORT=$port FOREMAN__DRIVERS_ENABLED=false "$bin" >"$log" 2>&1 &
  pid=$!
  health=""
  for _ in $(seq 1 60); do
    health="$(curl -sf "http://127.0.0.1:$port/api/health" || true)"
    [ -n "$health" ] && break
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.5
  done
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  echo "=== run $i: health=${health:-NONE}"
  grep -E "foreman db|migration|ERROR|Error" "$log" || true
  dummy="$(q "SELECT CASE WHEN EXISTS (SELECT 1 FROM sqlite_master WHERE name='zz_dummy') \
              THEN (SELECT count(*) FROM zz_dummy) ELSE 'n/a' END")"
  echo "    user_version=$(q 'PRAGMA user_version') zz_dummy_rows=$dummy"
done

echo "=== schema_migrations"
q "SELECT id || '  ' || applied_at FROM schema_migrations ORDER BY id" || true
