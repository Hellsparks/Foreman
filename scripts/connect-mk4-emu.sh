#!/usr/bin/env bash
# Foreman Connect on MK4-emu (Sim): link state, or unlink.
#
#   bash scripts/connect-mk4-emu.sh            link state (paired / live / websocket or HTTP)
#   bash scripts/connect-mk4-emu.sh --unlink   forget the pairing (its token stops working)
#
# Pairing itself is the owner's step: Settings > Printers > MK4-emu > Foreman Connect >
# Save settings file, put the file on the emulator's USB drive, then on its screen
# Settings > Network > Connect > Load Settings and switch Enabled on. PrusaLink's
# upload can't carry it (it only takes printable files: 415 "Not a GCODE"), and the
# file holds the printer's token, so this script never writes it anywhere.
# The server must be up on :9090 (scripts/server-restart.sh).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
curl -sf -m 3 "$BASE/api/health" >/dev/null || { echo "server not running on :9090"; exit 1; }
tok="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sf -m 20 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" "$@"; }

id="$(api "$BASE/api/printers" | jq -r '[.[] | select(.firmware == "prusalink" and (.name | test("mk4"; "i")))][0].id')"
[ "$id" != "null" ] || { echo "no MK4-emu printer in Foreman"; exit 1; }
if [ "${1:-}" = "--unlink" ]; then
  api -X DELETE "$BASE/api/printers/$id/connect" >/dev/null && echo "printer $id unlinked"
fi
api "$BASE/api/printers/$id/connect" | jq -c --arg id "$id" '{printer: ($id | tonumber), paired, link, host, port, warning}'
