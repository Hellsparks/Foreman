#!/usr/bin/env bash
# What OrcaSlicer's command line does when loose parts don't fit on one bed (doc 25
# multi-plate): slices COPIES copies of a Library STL with Auto-arrange on the hand-test
# server (:9190) and prints the job's state, plate count and message. Slicing only: no
# printer is touched, and the result is discarded.
#
#   bash scripts/slice-overflow-probe.sh <library-stl-id> [copies] [printer-id]
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="http://127.0.0.1:9190"
id="${1:?library STL id}"
copies="${2:-40}"
printer="${3:-null}"
tok="$(FOREMAN__DATA_DIR="$root/.dev-logs/scratch/try-9190/data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
h=(-H "Authorization: Bearer $tok" -H "Content-Type: application/json")
job="$(curl -s -m 30 "${h[@]}" -d "{\"printer_id\":$printer,\"parts\":[{\"library_id\":$id,\"copies\":$copies}],\"arrange\":true}" \
  "$base/api/slicing/jobs" | jq -r '.id // empty')"
[ -n "$job" ] || { echo "FAIL  slice not started"; exit 1; }
for _ in $(seq 1 120); do
  j="$(curl -s -m 10 "${h[@]}" "$base/api/slicing/jobs/$job")"
  st="$(echo "$j" | jq -r .state)"
  case "$st" in done|failed|cancelled) break ;; esac
  sleep 3
done
echo "$j" | jq -c '{state, plates: (.plates | length), error, warnings: (.warnings // [] | .[:3])}' | cut -c1-600
curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/slicing/jobs/$job"
