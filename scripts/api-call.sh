#!/usr/bin/env bash
# One API call to the local dev server with a fresh dev token.
#   scripts/api-call.sh PUT /api/printers/7 '{"name":"Sim"}'
# Prints the status line and the body.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
method="$1"; path="$2"; body="${3:-}"
token="$("$root/target/debug/foreman-server" dev-token 2>/dev/null)"
args=(-s -w '\nHTTP %{http_code}\n' -X "$method" -H "Authorization: Bearer $token")
[[ -n "$body" ]] && args+=(-H 'Content-Type: application/json' --data "$body")
curl "${args[@]}" "$base$path"
