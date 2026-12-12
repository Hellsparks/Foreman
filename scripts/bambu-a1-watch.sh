#!/usr/bin/env bash
# Poll the A1's status (printer id 4 by default) and print every change, for N seconds.
#   bash scripts/bambu-a1-watch.sh [seconds, default 120] [printer id]
# Read-only. Stops early once the state is "printing".
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SECS="${1:-120}"; ID="${2:-4}"
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
prev=""; end=$((SECONDS + SECS))
while [ $SECONDS -lt $end ]; do
  cur="$(curl -s -m 5 -H "Authorization: Bearer $T" "http://127.0.0.1:9090/api/printers" \
    | jq -c --argjson id "$ID" '.[] | select(.id==$id) | .status | {state,progress,filename,layer,remaining_time,display_message,print_message,print_end,hms_codes,nozzle,bed}')"
  [ "$cur" != "$prev" ] && echo "[${SECONDS}s] $cur"
  prev="$cur"
  case "$cur" in *'"state":"printing"'*) echo "PRINTING"; exit 0;; esac
  sleep 4
done
echo "TIMEOUT after ${SECS}s"; exit 1
