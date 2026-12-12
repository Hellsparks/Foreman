#!/usr/bin/env bash
# MK4-emu (a simulator) paused on a dialog from our own e2e job: answer that dialog
# with "Ok" through Foreman (as the owner asked), cancel the job, and report whether
# the printer is idle with no dialog. Restarts the dev server with Connect message
# tracing first so the dialog's current id is visible, then reads it from the status.
#
#   bash scripts/connect-mk4-clear.sh [CODE]   dialog code to answer (default 13828)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
CODE="${1:-13828}"
RUST_LOG="info,foreman_server::api::prusa_connect=trace" bash "$ROOT/scripts/server-restart.sh" >/dev/null
tok="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -s -m 20 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" "$@"; }
id="$(api "$BASE/api/printers" | jq -r '[.[] | select(.firmware == "prusalink" and (.name | test("mk4"; "i")))][0].id')"
[ "$id" != "null" ] || { echo "no MK4-emu printer in Foreman"; exit 1; }
for _ in $(seq 60); do
  [ "$(api "$BASE/api/printers/$id/connect" | jq -r '.link.live')" = true ] && break
  sleep 2
done
sleep 12
view() { api "$BASE/api/printers/$id/status" | jq -c '{state, filename, waiting_at_printer, dialog: (.dialog | if . then {id, code, title, text, buttons} else null end)}'; }
echo "before: $(view)"
d="$(api "$BASE/api/printers/$id/status" | jq -c '.dialog // empty')"
if [ -n "$d" ] && [ "$(jq -r .code <<<"$d")" = "$CODE" ]; then
  echo "answer Ok: HTTP $(api -o /dev/null -w '%{http_code}' -X POST "$BASE/api/printers/$id/commands/dialog" \
    --data "$(jq -c '{dialog_id: .id, button: "Ok"}' <<<"$d")")"
  sleep 4
else
  echo "no dialog $CODE in the status (got: ${d:-none}); not answering"
fi
echo "after answer: $(view)"
echo "grep of the printer's own messages with a dialog id:"
sed 's/\x1b\[[0-9;]*m//g' "$ROOT/.dev-logs/server.log" | grep -o '"dialog_id":[0-9]*,"state":"[A-Z]*"' | sort | uniq -c | head
