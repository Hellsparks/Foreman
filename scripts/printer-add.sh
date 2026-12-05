#!/usr/bin/env bash
# Add a Moonraker printer to the local dev server (skipped if one already has that URL),
# then show its status and webcam snapshot result.
#   scripts/printer-add.sh "Virtual Klipper" http://10.0.0.11:7125 [tag ...]
# If no server answers, starts target/debug/foreman-server and stops it again at the end.
set -euo pipefail
name="$1"; url="$2"; shift 2
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
bin="$root/target/debug/foreman-server"
started=""
if ! curl -sf "$base/api/health" >/dev/null; then
  mkdir -p "$root/.dev-logs"
  "$bin" >"$root/.dev-logs/printer-add-server.log" 2>&1 &
  started=$!
  trap 'kill "$started" 2>/dev/null; wait "$started" 2>/dev/null || true' EXIT
  for _ in $(seq 1 60); do curl -sf "$base/api/health" >/dev/null && break; sleep 0.5; done
  echo "started server pid $started: $(curl -s "$base/api/health")"
fi
token="$("$bin" dev-token 2>/dev/null)"
auth=(-H "Authorization: Bearer $token")

tags="[]"
if [ "$#" -gt 0 ]; then tags="$(printf '%s\n' "$@" | jq -R . | jq -sc .)"; fi

id="$(curl -s "${auth[@]}" "$base/api/printers" | jq --arg u "$url" '[.[] | select(.primary_url == $u)][0].id // empty')"
if [ -n "$id" ]; then
  echo "printer with $url already exists: id $id"
else
  body="$(jq -nc --arg n "$name" --arg u "$url" --argjson t "$tags" \
    '{name:$n, firmware:"moonraker", primary_url:$u, api_key:null, serial_number:null, access_code:null, tags:$t, sort_order:null}')"
  resp="$(curl -s -w '\n%{http_code}' "${auth[@]}" -H 'Content-Type: application/json' -d "$body" "$base/api/printers")"
  echo "POST /api/printers -> ${resp##*$'\n'}"
  echo "  ${resp%$'\n'*}"
  id="$(echo "${resp%$'\n'*}" | jq '.id')"
fi

sleep 5
echo "GET /api/printers/$id/status:"
curl -s "${auth[@]}" "$base/api/printers/$id/status" | jq -c '{state: (.state // .status // .), } ' 2>/dev/null | head -c 600; echo
echo "list entry:"
curl -s "${auth[@]}" "$base/api/printers" | jq -c --argjson i "$id" '.[] | select(.id == $i)' | head -c 800; echo
code="$(curl -s -o /dev/null -w '%{http_code} %{content_type} %{size_download}B' "${auth[@]}" "$base/api/printers/$id/snapshot")"
echo "GET /api/printers/$id/snapshot -> $code"
