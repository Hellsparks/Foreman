#!/usr/bin/env bash
# Multi-plate slicing against the real OrcaSlicer on the hand-test server (:9190):
# slices COPIES copies of a Library STL with Auto-arrange (they spill onto extra plates),
# queues every plate on the fleet queue, checks one item per plate, then removes the
# queue items, trashes the saved file and discards the job. No printer is touched
# (9190 has printer drivers off).
#
#   bash scripts/multi-plate-try-check.sh <library-stl-id> [copies] [printer-id]
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="http://127.0.0.1:9190"
id="${1:?library STL id}"
copies="${2:-12}"
printer="${3:-null}"
tok="$(FOREMAN__DATA_DIR="$root/.dev-logs/scratch/try-9190/data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
h=(-H "Authorization: Bearer $tok" -H "Content-Type: application/json")
fails=0
pass() { echo "PASS  $1  $2"; }
fail() { echo "FAIL  $1  $2"; fails=$((fails + 1)); }

job="$(curl -s -m 30 "${h[@]}" -d "{\"printer_id\":$printer,\"parts\":[{\"library_id\":$id,\"copies\":$copies}],\"arrange\":true}" \
  "$base/api/slicing/jobs" | jq -r '.id // empty')"
[ -n "$job" ] || { echo "FAIL  slice not started"; exit 1; }
for _ in $(seq 1 120); do
  j="$(curl -s -m 10 "${h[@]}" "$base/api/slicing/jobs/$job")"
  case "$(jq -r .state <<<"$j")" in done|failed|cancelled) break ;; esac
  sleep 3
done
n="$(jq '.plates | length' <<<"$j")"
[ "$(jq -r .state <<<"$j")" = done ] && [ "$n" -gt 1 ] && pass sliced "$n plates" || fail sliced "$(jq -c '{state,error}' <<<"$j")"

r="$(curl -s -m 60 "${h[@]}" -d '{"printer_id":null}' "$base/api/slicing/jobs/$job/queue-plates")"
[ "$(jq -r .queued <<<"$r")" = "$n" ] && pass queued "$(jq -r .queued <<<"$r") items, format $(jq -r .job.saved_format <<<"$r")" \
  || fail queued "$(cut -c1-300 <<<"$r")"
ids="$(jq -c '.job.saved_entry_ids' <<<"$r")"
items="$(curl -s -m 10 "${h[@]}" "$base/api/queue" | jq -c --argjson f "$ids" '[.. | objects | select(has("file_id") and has("plate") and (.file_id as $x | $f | index($x)))] | unique_by(.id)')"
plates="$(jq -c '[.[].plate] | sort' <<<"$items")"
want="$(jq -c '[.plates[].index] | sort' <<<"$j")"
if [ "$(jq -r '.job.saved_format' <<<"$r")" = gcode ]; then
  [ "$(jq length <<<"$items")" = "$n" ] && pass per-plate "one G-code file per plate" || fail per-plate "$items"
else
  [ "$plates" = "$want" ] && pass per-plate "plates $plates" || fail per-plate "got $plates, want $want"
fi

for q in $(jq -r '.[].id' <<<"$items"); do curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/queue/$q"; done
for e in $(jq -r '.[]' <<<"$ids"); do curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/library/entries/$e"; done
curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/slicing/jobs/$job"
echo "cleaned up: queue items, saved file(s) to the Library trash, slice job"
[ "$fails" = 0 ] && echo "RESULT: PASS" || { echo "RESULT: $fails FAILED"; exit 1; }
