#!/usr/bin/env bash
# Check the Printables hand import (doc 24 W6d) on the hand-test server
# (scripts/try-branch-server.sh): uploads a tiny STL as if downloaded by hand from a
# public Printables model (one read-only detail request to Printables), prints where it
# landed and its recorded source, then moves the test file to the Trash.
#
#   bash scripts/printables-hand-import-check.sh [printables-model-id]
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
model="${1:-359285}"
base="http://127.0.0.1:9190"
data="$root/.dev-logs/scratch/try-9190/data"
tok="$(FOREMAN__DATA_DIR="$data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
scratch="$root/.dev-logs/scratch/hand-import"; mkdir -p "$scratch"
printf 'solid foreman-hand-import-test\nendsolid foreman-hand-import-test\n' >"$scratch/foreman-hand-import-test.stl"

out="$(curl -s -m 60 -H "Authorization: Bearer $tok" \
  -F "file=@$scratch/foreman-hand-import-test.stl" \
  "$base/api/models-web/printables/hand-import?model_id=$model")"
id="$(echo "$out" | jq -r '.entries[0].id // empty')"
[ -n "$id" ] || { echo "FAIL  hand import: $out"; exit 1; }
echo "PASS  imported: $(echo "$out" | jq -r '.entries[0].path')"
src="$(curl -s -m 20 -H "Authorization: Bearer $tok" "$base/api/library/files/$id/source")"
echo "      source: $(echo "$src" | jq -c '{site, remote_model_id, remote_variant_id, title, licence_code}')"
curl -s -m 20 -o /dev/null -w "      test file to Trash: HTTP %{http_code}\n" -X DELETE \
  -H "Authorization: Bearer $tok" "$base/api/library/entries/$id"
