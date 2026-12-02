#!/usr/bin/env bash
# GET one or more API paths from the local dev server with a dev token.
#   scripts/api-get.sh /api/v1/filament?limit=1 /api/v1/spool/21
# Prints status, x-total-count (when present) and the first 300 bytes of each body.
# If no server answers, starts target/debug/foreman-server and stops it again at the end.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
bin="$root/target/debug/foreman-server"
started=""
if ! curl -sf "$base/api/health" >/dev/null; then
  mkdir -p "$root/.dev-logs"
  "$bin" >"$root/.dev-logs/api-get-server.log" 2>&1 &
  started=$!
  trap 'kill "$started" 2>/dev/null; wait "$started" 2>/dev/null || true' EXIT
  for _ in $(seq 1 60); do curl -sf "$base/api/health" >/dev/null && break; sleep 0.5; done
  echo "started server pid $started: $(curl -s "$base/api/health")"
fi
token="$("$bin" dev-token 2>/dev/null)"
for path in "$@"; do
  hdr="$(mktemp -p "$root/.dev-logs")"
  body="$(curl -s -D "$hdr" -H "Authorization: Bearer $token" "$base$path" || true)"
  status="$(head -1 "$hdr" | tr -d '\r')"
  total="$(grep -i '^x-total-count' "$hdr" | tr -d '\r' || true)"
  rm -f "$hdr"
  echo "GET $path -> $status ${total}"
  echo "  ${body:0:300}"
done
