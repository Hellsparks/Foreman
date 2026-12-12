#!/usr/bin/env bash
# Read-only GET against MK4-emu's PrusaLink with HTTP Digest, for exploring the API.
# The login comes from test-printers.local.toml [mk4-emu]; it goes to curl on stdin,
# never on the command line, and is never printed.
#
#   bash scripts/prusalink-get.sh /api/v1/status [/api/v1/info ...]
#   bash scripts/prusalink-get.sh -i /api/v1/files/usb/     (with response headers)
#
# Prints, per path: "== PATH  HTTP <code>" then the body (pretty JSON when it is JSON).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
[ -f "$TOML" ] || { echo "no $TOML"; exit 2; }
val() {
  awk -v s="[$1]" -v k="$2" '
    /^\[/ { in_s = ($0 == s); next }
    in_s && $1 == k { sub(/^[^=]*=[ \t]*/, ""); gsub(/^"|"$/, ""); print; exit }' "$TOML"
}
url="$(val mk4-emu url)"
headers=()
[ "${1:-}" = "-i" ] && { headers=(-i); shift; }
for p in "$@"; do
  body="$(printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)" |
    curl -s -m 20 --compressed -K - --digest "${headers[@]}" -w '\n%{http_code}' "$url$p")"
  code="${body##*$'\n'}"; body="${body%$'\n'*}"
  echo "== $p  HTTP $code"
  if [ ${#headers[@]} -eq 0 ] && jq . <<<"$body" >/dev/null 2>&1; then jq . <<<"$body"; else printf '%s\n' "$body"; fi
done
