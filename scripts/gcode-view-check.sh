#!/usr/bin/env bash
# The G-code view end to end: a scratch server (port 9196, own data dir, drivers and
# Spoolman off), the files given uploaded to its Library, their toolpaths fetched
# twice (first read, then from the cache; gzip on), then each opened in the Library's
# G-code view in a headless browser at 1920x1080 and 390x844: drawn, layer slider,
# playback, colour modes, plates. Screenshots in .dev-logs/gcode-view/.
# Build first (cargo check-all builds the server and the frontend it serves).
#   bash scripts/gcode-view-check.sh FILE.gcode [FILE.gcode.3mf ...]
set -u
ROOT="$(git rev-parse --show-toplevel)"
source "$ROOT/scripts/lib-nice.sh"
PORT=9196
BASE="http://127.0.0.1:$PORT"
OUT="$ROOT/.dev-logs/gcode-view"
RUN="$ROOT/.dev-logs/scratch/gcode-view-$(date +%Y%m%d-%H%M%S)"
BIN="${BIN:-$ROOT/target/debug/foreman-server}"
mkdir -p "$RUN/data" "$OUT"
server_pid=""
trap '[[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null' EXIT
[ -x "$BIN" ] || { echo "FAIL  $BIN not built (run cargo check-all)"; exit 1; }
[ $# -gt 0 ] || { echo "usage: scripts/gcode-view-check.sh FILE.gcode [...]"; exit 2; }
if ss -ltnH "sport = :$PORT" | grep -q .; then echo "FAIL  port $PORT is in use"; exit 1; fi

FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN__FRONTEND_DIR="$ROOT/frontend/dist" \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" FOREMAN__SPOOLMAN_ENABLED=false FOREMAN__DRIVERS_ENABLED=false \
  "$BIN" >"$RUN/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 60); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done

code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | sed -n 's/.*Setup code: \([A-Z0-9-]*\).*/\1/p' | head -1)"
password="$(head -c 24 /dev/urandom | base64)"
token="$(curl -s -H 'Content-Type: application/json' "$BASE/api/auth/setup" \
  --data "{\"code\":\"$code\",\"username\":\"check\",\"password\":\"$password\",\"remember\":false,\"return_token\":true}" | jq -r '.token // empty')"
[[ -n "$token" ]] || { echo "FAIL  setup (see $RUN/server.log)"; exit 1; }
# No first-run wizard over the Library.
curl -s -m 10 -o /dev/null -X POST -H "Authorization: Bearer $token" "$BASE/api/setup/skip"

fails=0
ids=()
for f in "$@"; do
  id="$(curl -s -H "Authorization: Bearer $token" -F "file=@$f" "$BASE/api/library/upload?path=Check" | jq -r '.entries[0].id // empty')"
  [[ -n "$id" ]] || { echo "FAIL  upload $f"; fails=$((fails + 1)); continue; }
  ids+=("$id")
  for pass in first cached; do
    # status, gzip, bytes on the wire, seconds, plates
    line="$(curl -s --compressed -o "$RUN/tp-$id.bin" -D "$RUN/tp-$id.head" -H "Authorization: Bearer $token" \
      -w '%{http_code} %{size_download} %{time_total}' "$BASE/api/library/files/$id/toolpath")"
    read -r status wire secs <<<"$line"
    gz="$(grep -ci '^content-encoding: gzip' "$RUN/tp-$id.head")"
    plates="$(sed -n 's/^x-plates: *\([0-9,]*\).*/\1/Ip' "$RUN/tp-$id.head" | tr -d '\r')"
    magic="$(head -c 4 "$RUN/tp-$id.bin")"
    ok=$([[ "$status" == 200 && "$magic" == GGPU && "$gz" == 1 ]] && echo PASS || echo FAIL)
    [[ $ok == FAIL ]] && fails=$((fails + 1))
    printf '%s  %-34s %s, %s MB on the wire, %s MB toolpath, %ss, plates [%s]\n' "$ok" "$(basename "$f" | cut -c1-24) $pass" \
      "$status" "$(awk "BEGIN{printf \"%.1f\", $wire/1048576}")" "$(awk "BEGIN{printf \"%.1f\", $(stat -c %s "$RUN/tp-$id.bin")/1048576}")" "$secs" "$plates"
  done
done
echo "      cache: $(ls "$RUN/data/cache/toolpath" 2>/dev/null | tr '\n' ' ')"

BASE="$BASE" TOKEN="$token" IDS="$(IFS=,; echo "${ids[*]}")" OUT="$OUT" "${NICE[@]}" node "$ROOT/scripts/gcode-view-shots.cjs"
rc=$?
echo "      shots in $OUT, server log $RUN/server.log"
[[ $fails -gt 0 ]] && exit 1
exit "$rc"
