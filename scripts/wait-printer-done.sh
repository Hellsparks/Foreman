#!/usr/bin/env bash
# Waits (read-only) until a printer on the running Foreman is no longer printing, so a
# restart doesn't land in the middle of its job. Polls every 30 s, gives up after an hour.
#   bash scripts/wait-printer-done.sh <printer-id>
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
id="$1"
for _ in $(seq 1 120); do
  token="$(FOREMAN__DATA_DIR="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
  state="$(curl -sf -H "Authorization: Bearer $token" "$base/api/printers" | jq -r --argjson id "$id" '.[] | select(.id == $id) | (.status.state // .state)')"
  case "$state" in
    printing|paused|preparing) sleep 30 ;;
    *) echo "printer $id: $state"; exit 0 ;;
  esac
done
echo "printer $id still printing after an hour"; exit 1
