#!/usr/bin/env bash
# A hand-test Foreman for the checked-out branch, next to the live one, on a COPY of the
# live data: same users, printers and accounts, but every printer stays offline.
#
#   bash scripts/try-branch-server.sh start          # build, start on :9190 (LAN); copies live only the first time
#   bash scripts/try-branch-server.sh start --fresh  # throw the copy away and copy live again
#   bash scripts/try-branch-server.sh stop
#
# - Reads the live data dir (FOREMAN_LIVE_DIR, default ~/.local/share/foreman) only:
#   the DB is copied with sqlite3 .backup, the rest with cp --reflink.
# - The copy lives in .dev-logs/scratch/try-9190/ and is kept across restarts (what you
#   did on the test server stays) until `start --fresh`.
# - In the copy: printer drivers off (FOREMAN__DRIVERS_ENABLED=false, also no Bambu
#   Cloud MQTT), phone-notification subscriptions removed (no duplicate pushes) and
#   scheduled backups removed (nothing written to the live backup folder).
# - Its own Spoolman port (7914) on a copy of the live spoolman.db, and its own config
#   file; nothing shared with the live server.
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/lib-nice.sh" 2>/dev/null || NICE=(nice -n 19)
live="${FOREMAN_LIVE_DIR:-$HOME/.local/share/foreman}"
port=9190
sm_port=7914
dir="$root/.dev-logs/scratch/try-9190"
data="$dir/data"
pidf="$dir/server.pid"
log="$dir/server.log"
bin="$root/target/debug/foreman-server"

stop() {
  if [ -f "$pidf" ] && kill -0 "$(cat "$pidf")" 2>/dev/null; then
    kill "$(cat "$pidf")"
    for _ in $(seq 1 20); do kill -0 "$(cat "$pidf")" 2>/dev/null || break; sleep 0.5; done
    echo "stopped test server (pid $(cat "$pidf"))"
  else
    echo "no test server running"
  fi
  rm -f "$pidf"
}

case "${1:-}" in
  stop) stop; exit 0 ;;
  start) ;;
  *) echo "usage: scripts/try-branch-server.sh start|stop"; exit 2 ;;
esac

stop >/dev/null
for p in $port $sm_port; do
  if ss -ltnH "sport = :$p" | grep -q .; then echo "FAIL  port $p is in use"; exit 1; fi
done
[ -f "$live/foreman.db" ] || { echo "FAIL  no live DB at $live"; exit 1; }

echo "building foreman-server (debug) for $(git -C "$root" rev-parse --abbrev-ref HEAD) $(git -C "$root" rev-parse --short HEAD)…"
mkdir -p "$dir"
if ! "${NICE[@]}" cargo build -q -p foreman-server >"$dir/build.log" 2>&1; then
  grep -E "^error" "$dir/build.log" | head; echo "FAIL  build (see $dir/build.log)"; exit 1
fi

if [ "${2:-}" = "--fresh" ] || [ ! -f "$data/foreman.db" ]; then
  echo "copying live data into $data…"
  rm -rf "$data"; mkdir -p "$data"
  # Everything but the DB files and old DB backups, as cheap reflink copies.
  for f in "$live"/* "$live"/.[!.]*; do
    [ -e "$f" ] || continue
    case "$(basename "$f")" in foreman.db|foreman.db-*|foreman.db.backup-*) continue ;; esac
    cp -a --reflink=auto "$f" "$data/"
  done
  # Consistent copies of the live DBs while they run (read-only on the live side).
  sqlite3 -readonly "$live/foreman.db" ".backup '$data/foreman.db'" || { echo "FAIL  DB copy"; exit 1; }
else
  echo "keeping the existing copy in $data (start --fresh to copy live again)"
fi
# The live Spoolman DB (spools, filaments) is Spoolman's default ~/.local/share/spoolman/
# (SPOOLMAN_LIVE_DIR to override), not Foreman's folder; the copy reads $data/spoolman/.
live_sm="${SPOOLMAN_LIVE_DIR:-$HOME/.local/share/spoolman}"
if [ -f "$live_sm/spoolman.db" ] && { [ "${2:-}" = "--fresh" ] || [ ! -f "$data/spoolman/.copied" ]; }; then
  mkdir -p "$data/spoolman"
  rm -f "$data/spoolman/spoolman.db" "$data/spoolman/spoolman.db-wal" "$data/spoolman/spoolman.db-shm"
  sqlite3 -readonly "$live_sm/spoolman.db" ".backup '$data/spoolman/spoolman.db'" || { echo "FAIL  Spoolman DB copy"; exit 1; }
  touch "$data/spoolman/.copied"
  echo "copied Spoolman data ($(sqlite3 -readonly "$data/spoolman/spoolman.db" 'select count(*) from spool') spools)"
fi
# Every start: no phone pushes, no scheduled backups from the copy.
sqlite3 "$data/foreman.db" "delete from push_subscription; delete from setting where key = 'backup.settings';" \
  || { echo "FAIL  could not neutralise the copy"; exit 1; }

FOREMAN__PORT=$port FOREMAN__HOST=0.0.0.0 FOREMAN__DATA_DIR="$data" FOREMAN__DRIVERS_ENABLED=false \
  FOREMAN__FRONTEND_DIR="$root/frontend/dist" \
  FOREMAN_CONFIG_FILE="$data/config.toml" SPOOLMAN_DIR_DATA="$data/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT=$sm_port \
  setsid "$bin" >"$log" 2>&1 </dev/null &
echo $! >"$pidf"
for _ in $(seq 1 60); do curl -sf -m 1 "http://127.0.0.1:$port/api/health" >/dev/null && break; sleep 0.5; done
h="$(curl -sf -m 3 "http://127.0.0.1:$port/api/health")" || { echo "FAIL  server did not come up (see $log)"; stop; exit 1; }
ip="$(ip -4 route get 1.1.1.1 2>/dev/null | grep -oP 'src \K[0-9.]+')"
echo "test server up: commit $(echo "$h" | jq -r .commit | cut -c1-7), pid $(cat "$pidf")"
echo "  http://localhost:$port   http://${ip:-<this-pc>}:$port"
echo "  log: $log"
