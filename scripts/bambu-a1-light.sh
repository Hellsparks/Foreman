#!/usr/bin/env bash
# A1 step a): one harmless, visible control command (chamber light on or off) and the
# printer's reply. Needs the server on :9090 and an "A1 go" from the owner.
#   bash scripts/bambu-a1-light.sh [on|off] [printer id, default 4]
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
STATE="${1:-on}"; ID="${2:-4}"
B=1.0; [ "$STATE" = off ] && B=0.0
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
echo "--- set_light $STATE"
curl -s -w '\nHTTP %{http_code}\n' -H "Authorization: Bearer $T" -X POST -H 'Content-Type: application/json' \
  -d "{\"brightness\":$B}" "http://127.0.0.1:9090/api/printers/$ID/commands/set_light"
echo "--- server log (request + reply)"
grep -E "bambu: (request published|reply|no reply)" "$ROOT/.dev-logs/server.log" | tail -4 | sed 's/\x1b\[[0-9;]*m//g'
