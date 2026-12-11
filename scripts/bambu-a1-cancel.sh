#!/usr/bin/env bash
# Cancel the print Foreman started on the A1 (owner said "A1 go", cancel now). ONE cancel, no retries.
#   bash scripts/bambu-a1-cancel.sh
# Gets a cancel confirm token, records progress, POSTs cancel via Foreman, waits for the printer to
# leave "printing", then reports state, the job record, the slot-2 spool and the plate-gate item.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE=http://127.0.0.1:9090
LOG="$ROOT/.dev-logs/a1-cancel.log"
PID=4; SPOOL=31
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
H=(-H "Authorization: Bearer $T")
say() { echo "[$(date -u +%H:%M:%S)] $*" | tee -a "$LOG"; }
status() { curl -s -m 5 "${H[@]}" $BASE/api/printers | jq -c --argjson id $PID '.[] | select(.id==$id) | .status | {state,progress,layer,remaining_time,print_end,hms_codes,print_message}'; }
state() { status | jq -r '.state // "?"'; }
spool_g() { curl -s "${H[@]}" $BASE/api/spools | jq -r --argjson id $SPOOL '.[].spool | select(.id==$id) | .remaining_weight'; }

: > "$LOG"
say "before cancel: $(status)"
[ "$(state)" = printing ] || { say "ABORT not printing"; exit 1; }
say "spool $SPOOL remaining before: $(spool_g) g"
say "running job: $(curl -s "${H[@]}" "$BASE/api/jobs?printer_id=$PID" | jq -c '(.jobs // .)[0] | {id,end,file_id,progress_confirmed,grams_planned}')"
TOKEN="$(curl -s -X POST "${H[@]}" $BASE/api/printers/$PID/confirm-cancel | jq -r '.confirm_token')"
PROG="$(status | jq -r '.progress')"
say "POST commands/cancel at progress $PROG"
CODE="$(curl -s -m 20 -o "$LOG.body" -w '%{http_code}' "${H[@]}" -X POST -H 'Content-Type: application/json' \
  -d "{\"confirm_token\":\"$TOKEN\"}" $BASE/api/printers/$PID/commands/cancel)"
say "cancel http $CODE $(cat "$LOG.body")"
[ "$CODE" = 204 ] || { say "STOP cancel refused"; exit 1; }
end=$((SECONDS + 60))
while [ $SECONDS -lt $end ]; do [ "$(state)" != printing ] && break; sleep 2; done
say "AFTER: $(status)"
sleep 15
say "spool $SPOOL remaining after: $(spool_g) g"
say "job: $(curl -s "${H[@]}" "$BASE/api/jobs?printer_id=$PID" | jq -c '(.jobs // .)[0]')"
say "attention: $(curl -s "${H[@]}" $BASE/api/attention | jq -c '[(.items // .)[]? | select((.printer_id // .printer // 0)==4) | {id, kind, title, message, state}] | .[0:3]')"
