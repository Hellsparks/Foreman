#!/usr/bin/env bash
# Slice one MakerWorld model on the hand-test server (scripts/try-branch-server.sh) end
# to end: import one print profile (a real MakerWorld download, counted against the
# account's daily limit), wait for it to land in the Library, slice it for a printer
# (no printer is contacted: the test server's drivers are off) and print the outcome.
#
#   bash scripts/slice-3mf-check.sh <makerworld-model-id> <profile title part> <printer-id>
#   bash scripts/slice-3mf-check.sh lib:<library-entry-id> - <printer-id>   # no download
#
# MODEL_ONLY=1 slices the geometry only (plate 1), as the Slicer's fallback button does.
# Example: bash scripts/slice-3mf-check.sh 2003920 "2 Wall" 4
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
model="${1:?model id}"; want="${2:?profile title part}"; printer="${3:?printer id}"
part='{}'
[ -n "${MODEL_ONLY:-}" ] && part='{"model_only":true,"plate":1}'
base="http://127.0.0.1:9190"
data="$root/.dev-logs/scratch/try-9190/data"
tok="$(FOREMAN__DATA_DIR="$data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token (is the test server's copy there?)"; exit 1; }
api() { curl -s -m 60 -H "Authorization: Bearer $tok" -H 'content-type: application/json' "$@"; }

if [[ "$model" == lib:* ]]; then
  lib="${model#lib:}"
else
detail="$(api "$base/api/models-web/model/makerworld/$model")"
vid="$(echo "$detail" | jq -r --arg w "$want" '[.variants[] | select(.kind=="profile" and (.title|contains($w)))][0].id // empty')"
title="$(echo "$detail" | jq -r --arg w "$want" '[.variants[] | select(.kind=="profile" and (.title|contains($w)))][0].title // empty')"
[ -n "$vid" ] || { echo "FAIL  no profile matching '$want'"; echo "$detail" | jq -r '.variants[].title' | head; exit 1; }
echo "profile: $title ($vid)"

sleep 1.2
imp="$(api -X POST -d "$(jq -nc --arg m "$model" --arg v "$vid" '{site:"makerworld",model_id:$m,variant_ids:[$v],again:false}')" "$base/api/models-web/import")"
outcome="$(echo "$imp" | jq -r '.outcome // empty')"
case "$outcome" in
  already_in_library) lib="$(echo "$imp" | jq -r '.entries[0].entry_id')" ;;
  started)
    tid="$(echo "$imp" | jq -r '.transfer.id')"
    dest="$(echo "$imp" | jq -r '.transfer.dest_path')"
    for _ in $(seq 1 90); do
      st="$(api "$base/api/transfers" | jq -r --arg t "$tid" '.[] | select(.id==$t) | .state' 2>/dev/null)"
      [ "$st" = done ] || [ "$st" = failed ] && break
      sleep 2
    done
    echo "import: ${st:-unknown} → $dest"
    lib="$(api "$base/api/library?path=$(jq -rn --arg p "$dest" '$p|@uri')" | jq -r '[.entries[]? // .[]? | select(.name|test("\\.3mf$"))][0].id // empty')"
    ;;
  *) echo "FAIL  import: $imp"; exit 1 ;;
esac
fi
[ -n "${lib:-}" ] || { echo "FAIL  no Library entry for the import"; exit 1; }
echo "library entry: $lib"

job="$(api -X POST -d "$(jq -nc --argjson p "$printer" --argjson l "$lib" --argjson x "$part" '{printer_id:$p,parts:[{library_id:$l} + $x]}')" "$base/api/slicing/jobs")"
jid="$(echo "$job" | jq -r '.id // .info.id // empty')"
[ -n "$jid" ] || { echo "FAIL  slice request: $job"; exit 1; }
for _ in $(seq 1 150); do
  j="$(api "$base/api/slicing/jobs/$jid")"
  st="$(echo "$j" | jq -r '.state // .info.state')"
  case "$st" in done|failed|cancelled) break ;; esac
  sleep 2
done
echo "slice: $st"
echo "$j" | jq -r '(.error // .info.error // empty), ((.warnings // .info.warnings // [])[] | "warning: " + .reason)'
log="$data/slicing/$jid/00000.log"
grep -h "Version Check" "$log" 2>/dev/null | head -2
[ "$st" = done ]
