#!/usr/bin/env bash
# A1 knob print from the external spool holder (slot 254).
#   bash scripts/bambu-a1-knob.sh dry     dry run: compat + upload, no start command
#   bash scripts/bambu-a1-knob.sh go      real print (owner confirmed plate clear)
# Needs the server on :9090 (scripts/server-restart.sh).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
MODE="${1:-dry}"
NAME="${2:-bambu}"
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
H=(-H "Authorization: Bearer $T")

PID="$(curl -s "${H[@]}" "$BASE/api/locations" | grep -o "\"name\":\"$NAME\",\"printer_id\":[0-9]*" | grep -o '[0-9]*$')"
[ -n "$PID" ] || { echo "FAIL  printer $NAME not found"; exit 1; }
echo "printer $NAME = id $PID"
curl -s "${H[@]}" "$BASE/api/locations" | grep -o "\"name\":\"$NAME\"[^}]*" | grep -o '"state":"[a-z]*"'

FID="$(curl -s "${H[@]}" "$BASE/api/library?path=Foreman%20samples" | grep -o '"id":[0-9]*,[^}]*knob[^}]*' | head -1 | grep -o '^"id":[0-9]*' | grep -o '[0-9]*')"
[ -n "$FID" ] || { echo "FAIL  knob file not found in library"; exit 1; }
echo "knob file id = $FID"

echo "--- compat check"
curl -s "${H[@]}" "$BASE/api/send/check/$FID?plate=1"; echo

DRY=true; [ "$MODE" = go ] && DRY=false
BODY="{\"file_id\":$FID,\"printer_id\":$PID,\"mode\":\"print_now\",\"plate_confirm\":true,\"dry_run\":$DRY,\"plate\":1,\"slots\":[{\"tool\":0,\"slot\":254}]}"
echo "--- send (dry_run=$DRY)"
curl -s "${H[@]}" -X POST -H 'Content-Type: application/json' -d "$BODY" "$BASE/api/send"; echo
