#!/usr/bin/env bash
# Headless look at the owner's running Foreman (default http://127.0.0.1:9090): Settings ›
# Slicing, the Slicer with an STL, its links, the swatch buttons. Opens and reads only.
# With --import it also runs "Copy my presets from OrcaSlicer" (reads the owner's Orca
# user presets, writes copies into Foreman's own data folder).
#   bash scripts/live-9090-check.sh [--import] [stl-name]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/lib-nice.sh" 2>/dev/null || NICE=(nice -n 19)
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
do_import=""
[ "${1:-}" = "--import" ] && { do_import=1; shift; }
stl_name="${1:-Stealthburner Face Cut.stl}"
out="$root/.dev-logs/live-9090"
mkdir -p "$out"
token="$(FOREMAN__DATA_DIR="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sf -X "$1" -H "Authorization: Bearer $token" "$base$2"; }
echo "running: $(api GET /api/health | jq -r .commit | cut -c1-7)"
if [ -n "$do_import" ]; then
  r="$(api POST /api/slicing/presets/import || echo '{"error":true}')"
  echo "$r" | jq -c '{imported: (.imported|length?), skipped: (.skipped|length?), error}' | sed 's/^/import: /'
  [ "$(echo "$r" | jq 'has("imported")')" = true ] && echo "PASS  Copy my presets from OrcaSlicer" || echo "FAIL  Copy my presets from OrcaSlicer"
fi
db="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}/foreman.db"
stl="$(sqlite3 -readonly "$db" "select id from library_entry where deleted_at is null and (path = '${stl_name//\'/\'\'}' or path like '%/${stl_name//\'/\'\'}') limit 1")"
[ -n "$stl" ] || { echo "FAIL  no library entry named $stl_name"; exit 1; }
BASE="$base" TOKEN="$token" OUT="$out" STL="$stl" "${NICE[@]}" node "$root/scripts/live-9090-shots.cjs"
