#!/usr/bin/env bash
# Create the red PLA test spool in Foreman's built-in Spoolman (unless it exists) and assign it to the
# A1's AMS slot 2 (printer 4, tool 2) through Foreman's own load path. No printer command is sent: the
# assignment is Foreman-side only. Confirms via the API and prints the spool id and remaining weight.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
API=http://127.0.0.1:9090
NAME="Red PLA (A1 slot 2)"
started=0
if ! curl -fs $API/api/health >/dev/null 2>&1; then
  bash "$ROOT/scripts/server-restart.sh" >/dev/null 2>&1
  started=1
  sleep 6
fi
TOKEN="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
H=(-H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json")

ID="$(curl -fs "${H[@]}" $API/api/spools | jq -r --arg n "$NAME" '[.[].spool | select(.name==$n)][0].id // empty')"
if [ -z "$ID" ]; then
  BODY="$(jq -n --arg n "$NAME" '{
    new_filament: { vendor_name: "Unknown", name: $n, material: "PLA", modifiers: [],
      colour_kind: "single", colours: ["C12E1E"], diameter: 1.75 },
    initial_weight: 1000, spool_weight: 250,
    comment: "created for the A1 deduction test - owner will correct vendor/weight later",
    quantity: 1 }')"
  ID="$(curl -fs "${H[@]}" -X POST -d "$BODY" $API/api/spools | jq -r '.spools[0].id')"
  echo "created spool $ID"
else
  echo "spool $ID already exists"
fi

echo "load -> printer 4 tool 2:"
curl -s "${H[@]}" -X POST -d "$(jq -n --argjson id "$ID" '{tool:2, spool_id:$id}')" $API/api/printers/4/spools/load \
  | jq -c '{ok: (.error|not), error, warnings}' 2>/dev/null || true

echo "slots now:"
curl -fs "${H[@]}" $API/api/printers/4/spools | jq -c '.[] | {tool, label, spool_id, writable}'
echo "spool:"
curl -fs "${H[@]}" $API/api/spools | jq -c --argjson id "$ID" '.[].spool | select(.id==$id) | {id, vendor, name, material, color_hex, diameter, initial_weight, spool_weight, remaining_weight, comment}'

[ "$started" = 1 ] && bash "$ROOT/scripts/server-restart.sh" --stop >/dev/null 2>&1
exit 0
