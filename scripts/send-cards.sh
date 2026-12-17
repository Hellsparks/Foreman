#!/usr/bin/env bash
# Prints what Send's printer cards say for Library files on a running server
# (read only: GET /api/send/check/<id> and the file's meta).
#   FOREMAN_URL=http://127.0.0.1:9194 FOREMAN__DATA_DIR=~/foreman-slicer-test scripts/send-cards.sh 6 7
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
token="$("$root/target/debug/foreman-server" dev-token 2>/dev/null)"
for id in "$@"; do
  echo "== file $id"
  curl -sf -H "Authorization: Bearer $token" "$base/api/library/files/$id" |
    jq -r '"  name: \(.entry.name)  thumb: \(.entry.thumb_url != null)  part: \(.meta.part)  bed: \(.meta.bed_width)×\(.meta.bed_depth)"'
  curl -sf -H "Authorization: Bearer $token" "$base/api/send/check/$id" |
    jq -r '.[] | "  \(.printer_name): [\(.verdict)] \(.reason)  fix: \(.quick_fix)"'
done
