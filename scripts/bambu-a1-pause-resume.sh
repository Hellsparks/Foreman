#!/usr/bin/env bash
# A1 pause/resume + deduction test (owner said "A1 go", plate clear). ONE run, no retries.
#   bash scripts/bambu-a1-pause-resume.sh          send, pause once, resume, finish
#   bash scripts/bambu-a1-pause-resume.sh finish   send and let it run to the end (no pause)
# Sends the knob (library file, plate 1, filament 0 -> slot 2) through Foreman's Send, waits for
# "printing" (+60 s so it is really extruding), pauses once, waits for "paused", holds 30 s, resumes,
# waits for "printing", then watches until the print ends. Logs every state change to
# .dev-logs/a1-pause-resume.log. Stops (leaving the printer as it is) on any refusal or timeout.
# Needs the server on :9090 at HEAD (scripts/server-restart.sh).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE=http://127.0.0.1:9090
LOG="$ROOT/.dev-logs/a1-pause-resume.log"
PID=4; SLOT=2; SPOOL=31
# Dev tokens last 30 min and a full run is longer: mint a fresh one at every poll (refresh).
refresh() { T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"; H=(-H "Authorization: Bearer $T"); }
refresh
say() { echo "[$(date -u +%H:%M:%S)] $*" | tee -a "$LOG"; }
status() { refresh; curl -s -m 5 "${H[@]}" $BASE/api/printers | jq -c --argjson id $PID '.[] | select(.id==$id) | .status | {state,progress,layer,remaining_time,print_end,hms_codes,print_message}'; }
state() { status | jq -r '.state // "?"'; }
spool_g() { curl -s "${H[@]}" $BASE/api/spools | jq -r --argjson id $SPOOL '.[].spool | select(.id==$id) | .remaining_weight'; }
wait_state() { # want, seconds
  local end=$((SECONDS + $2)) s
  while [ $SECONDS -lt $end ]; do s="$(state)"; [ "$s" = "$1" ] && return 0; sleep 3; done
  return 1
}
cmd() { say "POST commands/$1"; curl -s -m 20 "${H[@]}" -X POST -H 'Content-Type: application/json' -d '{}' $BASE/api/printers/$PID/commands/$1 | tee -a "$LOG"; echo | tee -a "$LOG"; }

: > "$LOG"
say "preflight: $(status)"
[ "$(state)" = idle ] || { say "ABORT printer is not idle"; exit 1; }
say "slot assignments: $(curl -s "${H[@]}" $BASE/api/printers/$PID/spools | jq -c '[.[] | select(.spool_id != null) | {tool, spool_id}]')"
START_G="$(spool_g)"; say "spool $SPOOL remaining before: $START_G g"

FID="$(curl -s "${H[@]}" "$BASE/api/library?path=Foreman%20samples" | grep -o '"id":[0-9]*,[^}]*knob[^}]*' | head -1 | grep -o '^"id":[0-9]*' | grep -o '[0-9]*')"
[ -n "$FID" ] || { say "ABORT knob not in library"; exit 1; }
BODY="{\"file_id\":$FID,\"printer_id\":$PID,\"mode\":\"print_now\",\"plate_confirm\":true,\"dry_run\":false,\"plate\":1,\"slots\":[{\"tool\":0,\"slot\":$SLOT}]}"
say "send: $BODY"
RESP="$(curl -s -m 120 "${H[@]}" -X POST -H 'Content-Type: application/json' -d "$BODY" $BASE/api/send)"
say "send reply: $RESP"
echo "$RESP" | jq -e '.ok == true' >/dev/null 2>&1 || { say "ABORT send refused"; exit 1; }

wait_state printing 150 || { say "ABORT never reached printing: $(status)"; exit 1; }
say "PRINTING: $(status)"
if [ "${1:-}" = finish ]; then
  say "finish mode: no pause/resume, letting the print run to the end"
else
  sleep 60
  say "before pause: $(status)"
  cmd pause
  wait_state paused 40 || { say "STOP pause not reflected in 40 s: $(status)"; exit 1; }
  say "PAUSED: $(status)"
  sleep 30
  cmd resume
  wait_state printing 40 || { say "STOP resume not reflected in 40 s: $(status)"; exit 1; }
  say "RESUMED: $(status)"
fi

# let it finish (plate 1 is about 35 min); log a line every 5 minutes
end=$((SECONDS + 4200)); last=0
while [ $SECONDS -lt $end ]; do
  s="$(state)"
  # An empty/"?" state is a failed query, not the end of the print.
  if [ "$s" != "?" ] && [ "$s" != printing ] && [ "$s" != paused ]; then break; fi
  if [ $((SECONDS - last)) -ge 300 ]; then say "progress: $(status)"; last=$SECONDS; fi
  sleep 5
done
say "ENDED: $(status)"
sleep 10
refresh
say "spool $SPOOL remaining after: $(spool_g) g (before $START_G g)"
JOB="$(curl -s "${H[@]}" "$BASE/api/jobs?printer_id=$PID" | jq -c '(.jobs // .)[0]')"
say "job: $JOB"
