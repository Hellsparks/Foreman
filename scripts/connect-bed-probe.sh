#!/usr/bin/env bash
# Foreman Connect on MK4-emu: what the printer's telemetry says about the bed while
# Foreman sets its target to 35 and back to 0. Restarts the dev server on :9090 with
# Connect message tracing, waits for MK4-emu to link again, sends both targets
# through the API, and prints the bed fields of every message plus Foreman's view.
# MK4-emu is a simulator; only its bed target is touched, and it ends at 0.
#
#   bash scripts/connect-bed-probe.sh [SECONDS]   wait after each target (default 12)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
LOG="$ROOT/.dev-logs/server.log"
WAIT="${1:-12}"
RUST_LOG="info,foreman_server::api::prusa_connect=trace" bash "$ROOT/scripts/server-restart.sh" >/dev/null
tok="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -s -m 20 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" "$@"; }
id="$(api "$BASE/api/printers" | jq -r '[.[] | select(.firmware == "prusalink" and (.name | test("mk4"; "i")))][0].id')"
[ "$id" != "null" ] || { echo "no MK4-emu printer in Foreman"; exit 1; }
for _ in $(seq 60); do
  [ "$(api "$BASE/api/printers/$id/connect" | jq -r '.link.live')" = true ] && break
  sleep 2
done
echo "link: $(api "$BASE/api/printers/$id/connect" | jq -c '.link | {live, mode}')"
bed() { api "$BASE/api/printers/$id/status" | jq -c '.bed'; }
mark() { echo "--- $1 at line $(wc -l <"$LOG")"; }
echo "view before: $(bed)"
mark "set 35"
echo "set 35: HTTP $(api -o /dev/null -w '%{http_code}' -X POST "$BASE/api/printers/$id/commands/set_bed_temp" --data '{"target":35}')"
sleep "$WAIT"
echo "view after 35: $(bed)"
mark "set 0"
echo "set 0: HTTP $(api -o /dev/null -w '%{http_code}' -X POST "$BASE/api/printers/$id/commands/set_bed_temp" --data '{"target":0}')"
sleep "$WAIT"
echo "view after 0: $(bed)"
mark "end"
echo "--- bed fields in the printer's messages (oldest first):"
sed 's/\x1b\[[0-9;]*m//g' "$LOG" | grep -n "connect: websocket message" \
  | grep -oE '^[0-9]+|"(temp_bed|target_bed)":[^,}]*|"event":"[A-Z_]*"' | paste -sd' ' | sed -E 's/ ([0-9]+) / \n\1 /g' \
  | grep -E "bed|event" | tail -40
