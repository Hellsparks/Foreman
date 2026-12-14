#!/usr/bin/env bash
# The Controls panel's position and homed state against Sim (Klipper simulator): a
# scratch server (port 9193, own data dir), Sim added as its printer, motors off /
# home / jog through Foreman with the status checked after each, and headless
# screenshots at desktop and 390 px. Does nothing unless Sim is idle. Build first.
#   bash scripts/toolhead-check.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
PORT=9193
BASE="http://127.0.0.1:$PORT"
RUN="$ROOT/.dev-logs/scratch/toolhead-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
TOML="$ROOT/test-printers.local.toml"
mkdir -p "$RUN/data"
val() { awk -v s="[$1]" -v k="$2" '/^\[/{in_s=($0==s);next} in_s&&$1==k{sub(/^[^=]*=[ \t]*/,"");gsub(/^"|"$/,"");print;exit}' "$TOML" 2>/dev/null; }
sim_host="$(val sim host)"
SIM="http://${sim_host:-10.0.0.11}:7125"
fails=0; server_pid=""
check() { if [[ "$2" == "$3" ]]; then printf 'PASS  %-22s %s\n' "$1" "$2"; else printf 'FAIL  %-22s got %s, want %s\n' "$1" "$2" "$3"; fails=$((fails + 1)); fi; }
trap '[[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null' EXIT

state="$(curl -s -m 5 "$SIM/printer/objects/query?print_stats" | jq -r '.result.status.print_stats.state')"
case "$state" in
  standby | complete | cancelled) echo "PASS  sim-idle               $state" ;;
  *) echo "FAIL  sim-idle               Sim is '$state'; not touching it"; exit 1 ;;
esac

FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" FOREMAN__SPOOLMAN_ENABLED=false \
  "$BIN" >"$RUN/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 60); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done

code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | sed -n 's/.*Setup code: \([A-Z0-9-]*\).*/\1/p' | head -1)"
password="$(head -c 24 /dev/urandom | base64)"
token="$(curl -s -H 'Content-Type: application/json' "$BASE/api/auth/setup" \
  --data "{\"code\":\"$code\",\"username\":\"check\",\"password\":\"$password\",\"remember\":false,\"return_token\":true}" | jq -r '.token // empty')"
[[ -n "$token" ]] || { echo "FAIL  setup (see $RUN/server.log)"; exit 1; }
api() { curl -s -m 60 -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }
pid="$(api POST /api/printers "{\"name\":\"Sim\",\"firmware\":\"moonraker\",\"primary_url\":\"$SIM\",\"api_key\":null,\"serial_number\":null,\"access_code\":null,\"tags\":[],\"sort_order\":null}" | jq -r '.id // empty')"

motion() { api GET "/api/printers/$pid/status" | jq -c '.motion // null'; }
# settle JQ-FILTER WANT: wait for the status to say WANT, then report it.
settle() {
  local got=""
  for _ in $(seq 1 30); do got="$(motion | jq -c "$1")"; [[ "$got" == "$2" ]] && break; sleep 0.5; done
  check "$3" "$got" "$2"
}
send() { api POST "/api/printers/$pid/commands/$1" "${2:-{\}}" >/dev/null; }
shots() { BASE="$BASE" TOKEN="$token" PRINTER="$pid" OUT="$RUN" TAG="$1" node "$ROOT/scripts/toolhead-shots.cjs" || fails=$((fails + 1)); }

settle '.homed | type' '"array"' status-has-motion
send motors_off
settle '.homed' '[false,false,false]' motors-off-unhomed
shots unhomed
send home '{"axes":["X","Y"]}'
settle '.homed' '[true,true,false]' home-xy
shots xy
send home
settle '.homed' '[true,true,true]' home-all
before="$(motion | jq '.position[0]')"
send jog '{"x":-10}'
settle "(.position[0] - ($before - 10) | fabs) < 0.001" true jog-x-moves
settle '.absolute' 'true' absolute-after-jog
shots homed

echo "screenshots and logs in $RUN"
exit $((fails > 0))
