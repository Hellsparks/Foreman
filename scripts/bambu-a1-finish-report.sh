#!/usr/bin/env bash
# Read-only: wait for the A1's running job to end, then print the end state, the spool, the job record
# and the plate-gate lines of the server log. Mints a fresh dev token on every poll (they last 30 min).
#   bash scripts/bambu-a1-finish-report.sh [spool id, default 31] [max seconds, default 1800]
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE=http://127.0.0.1:9090
PID=4; SPOOL="${1:-31}"; MAX="${2:-1800}"
api() { curl -s -m 8 -H "Authorization: Bearer $("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)" "$BASE$1"; }
status() { api /api/printers | jq -c --argjson id $PID '.[] | select(.id==$id) | .status | {state,progress,layer,remaining_time,print_end,hms_codes,print_message}'; }
end=$((SECONDS + MAX))
while [ $SECONDS -lt $end ]; do
  s="$(status | jq -r '.state // empty')"
  [ -n "$s" ] && [ "$s" != printing ] && [ "$s" != paused ] && break
  sleep 5
done
sleep 15
echo "END: $(status)"
echo "spool $SPOOL: $(api /api/spools | jq -r --argjson id "$SPOOL" '.[].spool | select(.id==$id) | "remaining \(.remaining_weight) g"')"
echo "job: $(api "/api/jobs?printer_id=$PID" | jq -c '(.jobs // .)[0]')"
echo "attention: $(api /api/attention | jq -c '[.[] | select(.printer_id==4) | {id,kind,title}]')"
echo "--- server log"
sed -E 's/\x1b\[[0-9;]*m//g' "$ROOT/.dev-logs/server.log" | grep -E "plate-cleared requested|plate cleared|job ended|filament deducted|print_finished|queue item finished" | tail -n 8 | cut -c1-300
