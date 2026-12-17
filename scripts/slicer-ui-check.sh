#!/usr/bin/env bash
# The slicer popup end to end in a headless browser, with the OrcaSlicer installed
# here: a scratch server (port 9195, own data dir, drivers and Spoolman off, so no
# printer is touched), a made-up A1 (mapped, all its nozzle sizes) and a made-up
# Klipper printer (not mapped), two boxes in the Library. Then Prepare (All settings
# open), Slicing and Result at 1920x1080 and 390x844, saved to .dev-logs/slicer-ui/.
# Build first (cargo check-all builds the server and the frontend it serves).
#   bash scripts/slicer-ui-check.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
source "$ROOT/scripts/lib-nice.sh"
PORT=9195
BASE="http://127.0.0.1:$PORT"
OUT="$ROOT/.dev-logs/slicer-ui"
RUN="$ROOT/.dev-logs/scratch/slicer-ui-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$OUT"
server_pid=""
trap '[[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null' EXIT
[ -x "$BIN" ] || { echo "FAIL  $BIN not built (run cargo check-all)"; exit 1; }

box() {
  local w=$1 d=$2 h=$3
  local v=("0 0 0" "$w 0 0" "$w $d 0" "0 $d 0" "0 0 $h" "$w 0 $h" "$w $d $h" "0 $d $h")
  local f=(0 2 1 0 3 2 4 5 6 4 6 7 0 1 5 0 5 4 1 2 6 1 6 5 2 3 7 2 7 6 3 0 4 3 4 7)
  echo "solid box"
  for ((i = 0; i < 36; i += 3)); do
    printf 'facet normal 0 0 0\nouter loop\nvertex %s\nvertex %s\nvertex %s\nendloop\nendfacet\n' \
      "${v[${f[i]}]}" "${v[${f[i+1]}]}" "${v[${f[i+2]}]}"
  done
  echo "endsolid box"
}

FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" FOREMAN__SPOOLMAN_ENABLED=false FOREMAN__DRIVERS_ENABLED=false \
  "$BIN" >"$RUN/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 60); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done

code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | sed -n 's/.*Setup code: \([A-Z0-9-]*\).*/\1/p' | head -1)"
password="$(head -c 24 /dev/urandom | base64)"
token="$(curl -s -H 'Content-Type: application/json' "$BASE/api/auth/setup" \
  --data "{\"code\":\"$code\",\"username\":\"check\",\"password\":\"$password\",\"remember\":false,\"return_token\":true}" | jq -r '.token // empty')"
[[ -n "$token" ]] || { echo "FAIL  setup (see $RUN/server.log)"; exit 1; }
api() { curl -s -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }

for _ in $(seq 1 120); do
  st="$(api GET /api/slicing/status)"
  [[ "$(jq -r .preset_count <<<"$st")" -gt 0 ]] 2>/dev/null && break
  sleep 0.5
done
echo "      orca: $(jq -c '{found: .orca.found, version: .orca.version, how: .orca.how}' <<<"$st")"

a1="$(api POST /api/printers '{"name":"A1 (made up)","firmware":"bambu","host":"192.0.2.21"}' | jq -r .id)"
api POST /api/printers '{"name":"Klipper (made up)","firmware":"moonraker","host":"192.0.2.22"}' >/dev/null
api PUT "/api/slicing/printers/$a1" '{"machine_preset":"Bambu Lab A1 0.4 nozzle","nozzle":0.4,"default_process":"0.20mm Standard @BBL A1","allowed_processes":[],"swatch_process":null}' >/dev/null
box 40 20 10 >"$RUN/bracket.stl"
box 20 20 30 >"$RUN/cube.stl"
up() { curl -s -H "Authorization: Bearer $token" -F "file=@$1" "$BASE/api/library/upload?path=Models" | jq -r '.entries[0].id'; }
ids="$(up "$RUN/bracket.stl"),$(up "$RUN/cube.stl")"

BASE="$BASE" TOKEN="$token" IDS="$ids" OUT="$OUT" "${NICE[@]}" node "$ROOT/scripts/slicer-ui-shots.cjs"
rc=$?
echo "      shots in $OUT, server log $RUN/server.log"
exit "$rc"
