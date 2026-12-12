#!/usr/bin/env bash
# Filament engine check without any printer: starts this build on a scratch data dir with
# its Spoolman on 7912 (the port Moonraker / OctoPrint-Spoolman are pointed at), then
#   1. sends the requests Moonraker makes (PUT /use, PATCH remaining_weight) to 7912 and
#      prints what the ledger and the spool say afterwards (doc 11 "check with a real
#      Moonraker-style request against 7912"),
#   2. gives a spool a range and takes headless shots (spool chip with a range, reweigh).
# Prints PASS/FAIL per step; always stops its server. Output: .dev-logs/usage-ui/.
#   bash scripts/usage-check.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$HERE/lib-nice.sh"
PORT="${E2E_PORT:-9292}"
SM_PORT="${E2E_SM_PORT:-7912}"
BASE="http://127.0.0.1:$PORT"
SM="http://127.0.0.1:$SM_PORT"
RUN="$ROOT/.dev-logs/scratch/usage-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$RUN/spoolman" "$ROOT/.dev-logs/usage-ui"
fails=0; server_pid=""; token=""
pass() { printf 'PASS  %-24s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-24s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }
finish() {
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$server_pid" 2>/dev/null && kill -9 "$server_pid" 2>/dev/null
  fi
  echo "logs: $RUN"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}
trap finish EXIT
trap 'exit 130' INT TERM

curl -s -m 1 "$BASE/api/health" >/dev/null && { fail port "port $PORT in use"; exit 1; }
curl -s -m 1 "$SM/api/v1/health" >/dev/null && { fail port "port $SM_PORT in use"; exit 1; }
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && { fail build; exit 1; }
FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT="$SM_PORT" \
  setsid "$BIN" >"$RUN/server.log" 2>&1 </dev/null &
server_pid=$!
for _ in $(seq 1 120); do curl -sf -m 1 "$BASE/api/health" >"$RUN/health" 2>/dev/null && break; sleep 0.5; done
head="$(git -C "$ROOT" rev-parse --short HEAD)"
grep -q "$head" "$RUN/health" && pass server-up "commit $head" || { fail server-up "$(cat "$RUN/health" 2>/dev/null)"; exit 1; }
setup_code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$setup_code\",\"username\":\"e2e\",\"password\":\"usage-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] && pass admin-setup || { fail admin-setup; exit 1; }

api() { curl -s -m 20 -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }
sm() { curl -s -m 10 -X "$1" -H 'Content-Type: application/json' ${3:+--data "$3"} "$SM$2"; }

fil="$(sm POST /api/v1/filament '{"name":"Usage PLA","material":"PLA","density":1.24,"diameter":1.75,"weight":1000,"color_hex":"2F6FD6"}' | jq -r '.id // empty')"
spool="$(sm POST /api/v1/spool "{\"filament_id\":$fil,\"remaining_weight\":500}" | jq -r '.id // empty')"
spool2="$(sm POST /api/v1/spool "{\"filament_id\":$fil,\"remaining_weight\":30}" | jq -r '.id // empty')"
[[ -n "$spool" && -n "$spool2" ]] && pass fixtures "spools $spool, $spool2" || { fail fixtures "fil '$fil' spool '$spool'"; exit 1; }

# 1. The requests Moonraker (and OctoPrint-Spoolman) make against Foreman's Spoolman.
sm GET /api/v1/health | jq -e '.status' >/dev/null && pass spoolman-health || fail spoolman-health
use="$(sm PUT "/api/v1/spool/$spool/use" '{"use_weight": 12.5}')"
echo "PUT /use 12.5 -> remaining $(jq -r '.remaining_weight' <<<"$use") used $(jq -r '.used_weight' <<<"$use")"
jq -e '.remaining_weight == 487.5' <<<"$use" >/dev/null && pass moonraker-use "remaining 500 -> 487.5" || fail moonraker-use "$(jq -c '{used_weight, remaining_weight}' <<<"$use")"
for _ in $(seq 1 20); do   # the hook hands the row to a worker: wait for it
  usage="$(api GET "/api/spools/$spool/usage")"
  jq -e 'length >= 1' <<<"$usage" >/dev/null && break
  sleep 0.25
done
echo "ledger after /use:$(jq -c '.' <<<"$usage" | head -c 400)"
jq -e 'length == 1 and .[0].kind == "measured"' <<<"$usage" >/dev/null && pass use-in-ledger "one measured row" || fail use-in-ledger "$usage"
sm PUT "/api/v1/spool/$spool/use" '{"use_weight": 7.5}' >/dev/null
sleep 1
sm GET "/api/v1/spool/$spool" | jq -e '.remaining_weight == 480' >/dev/null && pass second-use "remaining 480" || fail second-use "not 480"
echo "range after two measured uses: $(sm GET "/api/v1/spool/$spool" | jq -c '.extra')"

# A direct remaining_weight PATCH is a reweigh: range back to 0.
patch="$(sm PATCH "/api/v1/spool/$spool" '{"remaining_weight": 470}')"
for _ in $(seq 1 20); do
  usage="$(api GET "/api/spools/$spool/usage")"
  jq -e 'any(.[]; .kind == "reweigh")' <<<"$usage" >/dev/null && break
  sleep 0.25
done
echo "ledger after PATCH remaining_weight 470: $(jq -c '[.[] | {kind, best: .grams.best}]' <<<"$usage")"
jq -e '.remaining_weight == 470' <<<"$patch" >/dev/null && jq -e 'any(.[]; .kind == "reweigh")' <<<"$usage" >/dev/null && pass moonraker-patch "remaining 470, reweigh row" || fail moonraker-patch "$(jq -c '{remaining_weight}' <<<"$patch")"
sleep 1
now="$(sm GET "/api/v1/spool/$spool" | jq -c '.extra')"
echo "extras on the spool after the reweigh (a GET): $now"
jq -e '(.remaining_min // null) == null and (.remaining_max // null) == null' <<<"$now" >/dev/null && pass range-reset "no range left (extras cleared)" || fail range-reset "$now (PATCH response said $(jq -c '.extra' <<<"$patch"))"

# Foreman's reweigh endpoint.
rw="$(api POST "/api/spools/$spool/reweigh" '{"remaining_weight": 455}')"
jq -e '.best == 455 and .min == 455 and .max == 455' <<<"$rw" >/dev/null && pass reweigh-endpoint "$(jq -c . <<<"$rw")" || fail reweigh-endpoint "$rw"

# 2. A spool with a range, for the shots: the extra fields the Spoolman way.
sm PATCH "/api/v1/spool/$spool2" '{"extra":{"remaining_min":"20","remaining_max":"40"}}' >/dev/null
sm PATCH "/api/v1/spool/$spool" '{"extra":{"remaining_min":"440","remaining_max":"470"}}' >/dev/null
row="$(api GET /api/spools | jq -c --argjson i "$spool2" '[.[] | select(.spool.id == $i)][0].spool | {remaining_weight, remaining_min, remaining_max}')"
echo "spool $spool2 in Foreman: $row"
jq -e '.remaining_min == 20 and .remaining_max == 40' <<<"$row" >/dev/null && pass range-visible "$row" || fail range-visible "$row"

BASE="$BASE" SPOOL="$spool" SPOOL_LOW="$spool2" TOKEN="$token" OUT="$ROOT/.dev-logs/usage-ui" \
  "${NICE[@]}" node "$HERE/usage-shots.cjs" 2>&1 | tee "$RUN/shots.log"
if grep -q "^FAIL" "$RUN/shots.log"; then fails=$((fails + 1)); fi
