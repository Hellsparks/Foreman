#!/usr/bin/env bash
# Foreman Connect on MK4-emu (Sim): link state, or unlink.
#
#   bash scripts/connect-mk4-emu.sh            link state (paired / live / websocket or HTTP)
#   bash scripts/connect-mk4-emu.sh --unlink   forget the pairing (its token stops working)
#   bash scripts/connect-mk4-emu.sh --serve    make a new settings file and serve it on the
#                                              LAN (random URL) until --stop-serve
#   bash scripts/connect-mk4-emu.sh --stop-serve  stop serving; the file stays, because
#                                              `e2e-sim.sh mk4-emu` pairs its own server
#                                              with the token in it
#   bash scripts/connect-mk4-emu.sh --delete-file  delete the file (after the e2e run)
#
# Loading the file is the owner's step: put it on the emulator's USB drive, then on its
# screen Settings > Network > Connect > Load Settings and switch Enabled on. PrusaLink's
# upload can't carry it (it only takes printable files: 415 "Not a GCODE"). The file
# holds the printer's token: it only lives in .dev-logs/scratch/connect-ini/ (gitignored)
# and its contents are never printed.
# The server must be up on :9090 (scripts/server-restart.sh).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
SERVE_DIR="$ROOT/.dev-logs/scratch/connect-ini"
SERVE_PORT=8443   # the dev machine's firewall lets 8443 in from the LAN (plain HTTP here)
# Anchored: a bare "http.server 8443" pattern also matches the shell that runs this.
stop_serving() { pkill -f "^python3 -m http.server $SERVE_PORT " 2>/dev/null || true; }
if [ "${1:-}" = "--stop-serve" ]; then
  stop_serving
  echo "stopped serving; the settings file stays for e2e-sim.sh mk4-emu (--delete-file after)"
  exit 0
fi
if [ "${1:-}" = "--delete-file" ]; then
  stop_serving
  rm -rf "$SERVE_DIR"
  echo "settings file deleted"
  exit 0
fi
curl -sf -m 3 "$BASE/api/health" >/dev/null || { echo "server not running on :9090"; exit 1; }
tok="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sf -m 20 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" "$@"; }

id="$(api "$BASE/api/printers" | jq -r '[.[] | select(.firmware == "prusalink" and (.name | test("mk4"; "i")))][0].id')"
[ "$id" != "null" ] || { echo "no MK4-emu printer in Foreman"; exit 1; }
if [ "${1:-}" = "--unlink" ]; then
  api -X DELETE "$BASE/api/printers/$id/connect" >/dev/null && echo "printer $id unlinked"
fi
if [ "${1:-}" = "--serve" ]; then
  mk4_host="$(awk '/^\[/{s=($0=="[mk4-emu]");next} s&&$1=="url"{sub(/^[^=]*=[ \t]*/,"");gsub(/"/,"");print;exit}' "$ROOT/test-printers.local.toml" | sed -E 's#^https?://##; s#[:/].*##')"
  lan_ip="$(ip -4 route get "$mk4_host" | awk '{for(i=1;i<NF;i++) if($i=="src"){print $(i+1); exit}}')"
  stop_serving
  rm -rf "$SERVE_DIR"
  dir="$SERVE_DIR/$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"
  mkdir -p "$dir"
  chmod 700 "$SERVE_DIR"
  : >"$SERVE_DIR/index.html"   # no directory listing: the random path is the only way in
  api -X POST "$BASE/api/printers/$id/connect" --data "$(jq -nc --arg h "$lan_ip" '{host: $h}')" \
    | jq -r '.ini' >"$dir/prusa_printer_settings.ini"
  grep -q '^\[service::connect\]' "$dir/prusa_printer_settings.ini" || { echo "no settings file from the server"; rm -rf "$SERVE_DIR"; exit 1; }
  echo "settings file: hostname = $(awk -F' *= *' '$1=="hostname"{print $2}' "$dir/prusa_printer_settings.ini"), port = $(awk -F' *= *' '$1=="port"{print $2}' "$dir/prusa_printer_settings.ini") (token not shown)"
  setsid python3 -m http.server "$SERVE_PORT" --bind "$lan_ip" --directory "$SERVE_DIR" >/dev/null 2>&1 </dev/null &
  sleep 1
  url="http://$lan_ip:$SERVE_PORT/${dir##*/}/prusa_printer_settings.ini"
  curl -sf -m 3 -o /dev/null "$url" || { echo "file server did not come up"; exit 1; }
  echo "download: $url"
  echo "stop serving with: bash scripts/connect-mk4-emu.sh --stop-serve (the file stays for the e2e run)"
fi
api "$BASE/api/printers/$id/connect" | jq -c --arg id "$id" '{printer: ($id | tonumber), paired, link, host, port, warning}'
