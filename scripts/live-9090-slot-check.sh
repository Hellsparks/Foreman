#!/usr/bin/env bash
# On the owner's running Foreman: slices Library model <model-id> for printer <printer-id>
# from slot <slot> (0-based), saves it, and shows what the file carries (filament colour,
# recorded slot) and what Send would print from. Never prints. The saved file is moved to
# the Library trash at the end.
#   bash scripts/live-9090-slot-check.sh <printer-id> <model-id> <slot>
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
data="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}"
printer="$1"; model="$2"; slot="$3"
token="$(FOREMAN__DATA_DIR="$data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sf -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$base$2"; }
job="$(api POST /api/slicing/jobs "{\"printer_id\":$printer,\"parts\":[{\"library_id\":$model}],\"filaments\":[{\"slot\":$slot}]}" | jq -r .id)"
echo "slice job $job"
for _ in $(seq 1 120); do
  st="$(api GET "/api/slicing/jobs/$job" | jq -r .state)"
  [ "$st" = done ] || [ "$st" = failed ] || [ "$st" = cancelled ] && break
  sleep 2
done
echo "state: $st"
[ "$st" = done ] || exit 1
entry="$(api POST "/api/slicing/jobs/$job/save" '{}' | jq -r .saved_entry_id)"
echo "saved as Library #$entry: $(sqlite3 -readonly "$data/foreman.db" "select path from library_entry where id=$entry")"
sqlite3 -readonly "$data/foreman.db" "select settings_json from slice_output where entry_id=$entry" | jq -c '{filaments, slots}'
file="$data/library/$(sqlite3 -readonly "$data/foreman.db" "select path from library_entry where id=$entry")"
unzip -p "$file" Metadata/project_settings.config | jq -c '{filament_colour}'
unzip -p "$file" Metadata/slice_info.config | grep -o '<filament id="1"[^>]*color="[^"]*"' | grep -o 'color="[^"]*"'
api GET "/api/send/check/$entry" | jq -c --argjson p "$printer" '.[] | select(.printer_id == $p) | {verdict, reason}'
api GET "/api/library/files/$entry" | jq -c '.meta.tools | map({index, colour})'
api DELETE "/api/library/entries/$entry" && echo "moved #$entry to the Library trash"
