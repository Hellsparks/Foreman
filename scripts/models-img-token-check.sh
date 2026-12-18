#!/usr/bin/env bash
# Desktop-app picture check on the hand-test server (:9190): takes one picture link from
# MakerWorld's Trending row and fetches it the way the desktop app does, with a 60 s URL
# token instead of the session header.
#
#   bash scripts/models-img-token-check.sh
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="http://127.0.0.1:9190"
tok="$(FOREMAN__DATA_DIR="$root/.dev-logs/scratch/try-9190/data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
img="$(curl -s -m 30 -H "Authorization: Bearer $tok" "$base/api/models-web/feed/makerworld/Trending" \
  | grep -o '/api/models-web/img?[^"]*' | head -1 | sed 's/\\u0026/\&/g')"
[ -n "$img" ] || { echo "FAIL  no picture link in the home rows"; exit 1; }
url_tok="$(curl -s -m 10 -H "Authorization: Bearer $tok" -H "Content-Type: application/json" \
  -d '{"path":"/api/models-web/img"}' "$base/api/auth/url-token" | jq -r '.token // empty')"
[ -n "$url_tok" ] || { echo "FAIL  URL token refused for the image proxy"; exit 1; }
code="$(curl -s -m 30 -o /dev/null -w '%{http_code} %{content_type}' "$base$img&token=$url_tok")"
case "$code" in
  200\ image/*) echo "PASS  picture with URL token: $code" ;;
  *) echo "FAIL  picture with URL token: $code"; exit 1 ;;
esac
code="$(curl -s -m 30 -o /dev/null -w '%{http_code}' "$base$img")"
[ "$code" = 401 ] && echo "PASS  picture without a token: 401" || echo "FAIL  picture without a token: $code"
