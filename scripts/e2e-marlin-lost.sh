#!/usr/bin/env bash
# Ender3-sim (Marlin over TCP, simulator): the connection drops in the middle of a print
# Foreman streams. The job must end as failed, with the grams Foreman counted up to then
# deducted exactly once, also after a server restart.
# Ender3-sim takes one TCP client and drops the old one when another connects, so a
# second connection (marlin-tcp-send.sh) is the lost link. About 2 minutes.
# Scratch data dir, port 9191; stop any other Foreman that has Ender3-sim added.
#   bash scripts/e2e-marlin-lost.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$HERE/lib-nice.sh"
PORT="${E2E_PORT:-9191}"; SM_PORT=$((PORT + 1))
BASE="http://127.0.0.1:$PORT"; SM="http://127.0.0.1:$SM_PORT"
TOML="$ROOT/test-printers.local.toml"
val() { awk -v s="[ender3-sim]" -v k="$1" '/^\[/{in_s=($0==s);next} in_s&&$1==k{sub(/^[^=]*=[ \t]*/,"");gsub(/^"|"$/,"");print;exit}' "$TOML" 2>/dev/null; }
ENDER="$(val host):$(val port)"
[[ "$ENDER" == ":" ]] && { echo "no [ender3-sim] in test-printers.local.toml" >&2; exit 2; }
RUN="$ROOT/.dev-logs/scratch/e2e-marlin-lost-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$RUN/spoolman"

fails=0; server_pid=""; token=""
pass() { printf 'PASS  %-18s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-18s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }
die() { fail "$@"; exit 1; }
wait_for() { local limit=$1; shift; local t0=$SECONDS; until "$@"; do (( SECONDS - t0 > limit )) && return 1; sleep 1; done; }
api() { curl -s -m 60 -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }
sm() { curl -s -m 10 -X "$1" -H 'Content-Type: application/json' ${3:+--data "$3"} "$SM$2"; }
start_server() {
  FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
    FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
    SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT="$SM_PORT" \
    setsid "$BIN" >>"$RUN/server.log" 2>&1 </dev/null &
  server_pid=$!
  wait_for 60 curl -sf -m 1 -o "$RUN/health" "$BASE/api/health" && grep -q "$(git -C "$ROOT" rev-parse --short HEAD)" "$RUN/health"
}
stop_server() {
  [[ -n "$server_pid" ]] || return 0
  kill "$server_pid" 2>/dev/null
  for _ in $(seq 1 20); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.5; done
  kill -0 "$server_pid" 2>/dev/null && kill -9 "$server_pid" 2>/dev/null
  server_pid=""
}
finish() {
  stop_server
  # Our print may have left the heaters on: off, now that nobody else holds the link.
  bash "$HERE/marlin-tcp-send.sh" --wait 1 "M104 S0" "M140 S0" >/dev/null
  echo "logs: $RUN"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}

ss -ltn | grep -qE ":($PORT|$SM_PORT)\b" && { echo "port $PORT or $SM_PORT in use" >&2; exit 2; }
t="$(bash "$HERE/marlin-tcp-send.sh" --wait 1 M105 | grep -oE '(T|B):[0-9.]+ /[0-9.]+' | tail -2 | tr '\n' ' ')"
if [[ -z "$t" ]] || grep -qE '/[1-9]' <<<"$t"; then echo "Ender3-sim not free ('$t'), not touching it" >&2; exit 1; fi
trap finish EXIT
trap 'exit 130' INT TERM
pass printer-free "$t"
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && die build
start_server && pass server-up || die server-up "$(cat "$RUN/health" 2>/dev/null)"
code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$code\",\"username\":\"e2e\",\"password\":\"e2e-lost-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] || die admin-setup

pid="$(api POST /api/setup/printers "{\"name\":\"Ender3-sim\",\"firmware\":\"marlin_tcp\",\"host\":\"$ENDER\",\"marlin\":{\"model\":\"ender3\",\"bed_x\":220,\"bed_y\":220,\"bed_z\":250,\"nozzle_diameter\":0.4,\"print_mode\":\"stream\"}}" | jq -r '.printer.id // empty')"
fil="$(sm POST /api/v1/filament '{"name":"E2E PLA","material":"PLA","density":1.24,"diameter":1.75,"weight":1000}' | jq -r '.id // empty')"
spool="$(sm POST /api/v1/spool "{\"filament_id\":${fil:-0},\"remaining_weight\":1000}" | jq -r '.id // empty')"
# 30 layers of 4 x 10 mm = 1200 mm, over 3 minutes. Marlin accepts about 16 moves ahead
# of the nozzle, so a short file would be fully sent (and counted) before the link drops.
GCODE="$RUN/Foreman_ender3_lost.gcode"
{
  printf '; estimated printing time (normal mode) = 4m 0s\n; filament used [mm] = 1200.0\n; filament_type = PLA\n'
  printf 'M140 S40\nM104 S175\nG28\nM190 S40\nM109 S175\nG90\nM83\nG92 E0\nG1 Z0.3 F600\nG1 X100 Y100 F6000\n'
  for l in $(seq 0 29); do
    printf '; LAYER:%d\nG1 X140 Y100 E10 F1500\nG1 X140 Y140 E10\nG1 X100 Y140 E10\nG1 X100 Y100 E10\n' "$l"
  done
  printf 'M104 S0\nM140 S0\n'
} >"$GCODE"
file_id="$(curl -s -m 30 -H "Authorization: Bearer $token" -F "file=@$GCODE" "$BASE/api/library/upload?path=" | jq -r '.entries[0].id // empty')"
[[ -n "$pid" && -n "$spool" && -n "$file_id" ]] && pass fixtures "printer $pid, spool $spool, file $file_id" || die fixtures "'$pid' '$spool' '$file_id'"
status() { api GET "/api/printers/$pid/status"; }
online() { [[ "$(status | jq -r '.state')" == idle ]]; }
wait_for 60 online || die printer-online "$(status | jq -c '{state}')"
api POST "/api/printers/$pid/spools/load" "{\"tool\":0,\"spool_id\":$spool,\"override_reason\":null}" >/dev/null
r="$(api POST /api/send "{\"file_id\":$file_id,\"printer_id\":$pid,\"mode\":\"print_now\",\"plate_confirm\":true,\"accept_manual_swaps\":false}")"
jq -e '.ok' <<<"$r" >/dev/null 2>&1 && pass send || die send "$(head -c 300 <<<"$r")"

job() { api GET "/api/jobs?printer_id=$pid&outcome=all&limit=5" | jq -c '.jobs[0] | {end, usage_source, outcome_confirmed, progress_confirmed, grams_used, grams_deducted}'; }
used() { sm GET "/api/v1/spool/$spool" | jq -r '.used_weight // 0'; }
ledger() { api GET "/api/spools/$spool/usage" | jq -c '[.[] | {kind, best: .grams.best, min: .grams.min, max: .grams.max}]'; }
counted() { status | jq -r '.tool_used_mm[0] // 0'; }
extruding() { awk -v m="$(counted)" 'BEGIN{exit !(m >= 300)}'; }
wait_for 240 extruding && pass extruding "$(counted) mm counted" || die extruding "$(status | jq -c '{state, progress, tool_used_mm}')"

# --- The link drops --------------------------------------------------------------------
bash "$HERE/marlin-tcp-send.sh" --wait 1 M105 >/dev/null
ended() { [[ "$(job | jq -r '.end')" != running ]]; }
wait_for 60 ended && pass job-ended "$(job)" || die job-ended "$(job)"
[[ "$(job | jq -r '"\(.end) \(.usage_source)"')" == "error foreman_stream" ]] && pass failed-streamed || fail failed-streamed "$(job)"
sleep 2
u="$(used)"
# The whole file is 1200 mm = 3.58 g; 300 mm = 0.89 g had been counted before the drop.
awk -v u="$u" 'BEGIN{exit !(u >= 0.88 && u < 3)}' && pass counted-part "spool used $u g (whole file: 3.58 g)" || fail counted-part "spool used $u g, want 0.88-3"
jq -e --argjson u "$u" 'length == 1 and .[0].kind == "measured" and ((.[0].best - $u) | fabs) < 0.006
  and .[0].min <= .[0].best and .[0].max >= .[0].best and (.[0].max - .[0].min) <= (0.02 * .[0].best + 0.011)' <<<"$(ledger)" >/dev/null \
  && pass ledger "$(ledger)" || fail ledger "used $u: $(ledger)"

stop_server
start_server || die server-restart
wait_for 60 online
sleep 5
[[ "$(used)" == "$u" ]] && pass once-after-restart "still $u g" || fail once-after-restart "$u g before, $(used) g after: $(ledger)"
