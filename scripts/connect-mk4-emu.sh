#!/usr/bin/env bash
# Foreman Connect on MK4-emu (Sim): pair it with the running Foreman server and put
# the settings file on its USB drive over PrusaLink. Then, on the emulator's screen:
# Settings > Network > Connect > Load Settings, and switch Enabled on.
#
#   bash scripts/connect-mk4-emu.sh            pair + upload the settings file
#   bash scripts/connect-mk4-emu.sh --status   link state only
#
# The server must be up on :9090 (scripts/server-restart.sh). The settings file
# carries the printer's Connect token: it goes from Foreman's answer straight into
# the upload, never into a file here, and is never printed. The PrusaLink login
# comes from test-printers.local.toml [mk4-emu] the same way (see prusalink-get.sh).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
BASE="http://127.0.0.1:9090"
[ -f "$TOML" ] || { echo "no $TOML"; exit 2; }
val() {
  awk -v s="[$1]" -v k="$2" '
    /^\[/ { in_s = ($0 == s); next }
    in_s && $1 == k { sub(/^[^=]*=[ \t]*/, ""); gsub(/^"|"$/, ""); print; exit }' "$TOML"
}
curl -sf -m 3 "$BASE/api/health" >/dev/null || { echo "server not running on :9090"; exit 1; }
tok="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sf -m 20 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" "$@"; }

id="$(api "$BASE/api/printers" | jq -r '[.[] | select(.firmware == "prusalink" and (.name | test("mk4"; "i")))][0].id')"
[ "$id" != "null" ] || { echo "no MK4-emu printer in Foreman"; exit 1; }
if [ "${1:-}" = "--status" ]; then
  api "$BASE/api/printers/$id/connect" | jq -c '{paired, link, host, port, warning}'
  exit 0
fi

url="$(val mk4-emu url)"
code="$(api -X POST -d '{}' "$BASE/api/printers/$id/connect" | jq -r '.ini' |
  curl -s -m 30 --digest -K <(printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)") \
    -X PUT -H "Content-Type: application/octet-stream" -H "Overwrite-File: ?1" \
    --data-binary @- -o /dev/null -w '%{http_code}' \
    "$url/api/v1/files/usb/prusa_printer_settings.ini")"
echo "printer $id paired; settings file upload to MK4-emu USB: HTTP $code"
api "$BASE/api/printers/$id/connect" | jq -c '{paired, link, host, port, warning}'
