#!/usr/bin/env bash
# Read-only: list active spools (id, material, colour, name) so the owner's new spool id can be confirmed.
# Starts the server if it is not up, queries /api/spools, stops it again only if this script started it.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
started=0
if ! curl -fs http://127.0.0.1:9090/api/health >/dev/null 2>&1; then
  bash "$ROOT/scripts/server-restart.sh" >/dev/null 2>&1
  started=1
  sleep 6
fi
TOKEN="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
curl -s -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9090/api/spools" > "$ROOT/.dev-logs/scratch/spools.json"
jq -r 'type, (if type=="array" then (.[0]|keys|tostring) else keys|tostring end)' "$ROOT/.dev-logs/scratch/spools.json"
[ "$started" = 1 ] && bash "$ROOT/scripts/server-restart.sh" --stop >/dev/null 2>&1
exit 0
