#!/usr/bin/env bash
# Read-only smoke test of the Models API (doc 24) against the REAL MakerWorld and
# Printables: sites, home rows, a feed, categories, search, a model page, an image
# through the proxy, a pasted link, usage and the sign-in/settings answers. GETs and one
# resolve-url POST only: no import, no sign-in, no download. Requests run ≥1.2 s apart.
#
#   bash scripts/models-web-smoke.sh              # own server: port 9190, scratch data
#   bash scripts/models-web-smoke.sh --url http://127.0.0.1:9090   # a running Foreman
#
# Own-server mode builds the debug server, starts it on 9190 with a fresh data folder in
# .dev-logs/scratch/models-smoke-data and stops it again. --url mode reads the token from
# FOREMAN__DATA_DIR (default the user service's ~/.local/share/foreman) and only reads.
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/lib-nice.sh" 2>/dev/null || NICE=(nice -n 19)
bin="$root/target/debug/foreman-server"
log="$root/.dev-logs/models-web-smoke.log"
mkdir -p "$root/.dev-logs"
pid=""
fails=0

if [ "${1:-}" = "--url" ]; then
  base="${2:?--url needs an address}"
  data="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}"
  [ -x "$bin" ] || { echo "FAIL  no debug server binary for dev-token (cargo build -p foreman-server)"; exit 1; }
else
  port=9190
  base="http://127.0.0.1:$port"
  data="$root/.dev-logs/scratch/models-smoke-data"
  if ss -ltnH "sport = :$port" | grep -q .; then
    echo "FAIL  port $port is in use"; exit 1
  fi
  if ! "${NICE[@]}" cargo build -q -p foreman-server >"$log" 2>&1; then
    grep -E "^error" "$log" | head; echo "FAIL  server build (see $log)"; exit 1
  fi
  sm_port=7914
  if ss -ltnH "sport = :$sm_port" | grep -q .; then
    echo "FAIL  Spoolman port $sm_port is in use"; exit 1
  fi
  rm -rf "$data"; mkdir -p "$data/spoolman"
  slog="$data/server.log"
  # Own Spoolman port and config file: nothing shared with a running Foreman.
  FOREMAN__PORT=$port FOREMAN__HOST=127.0.0.1 FOREMAN__DATA_DIR="$data" \
    FOREMAN_CONFIG_FILE="$data/config.toml" SPOOLMAN_DIR_DATA="$data/spoolman" \
    SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT=$sm_port \
    "$bin" >"$slog" 2>&1 </dev/null &
  pid=$!
  trap '[ -n "$pid" ] && kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null' EXIT
  for _ in $(seq 1 60); do curl -sf -m 1 "$base/api/health" >/dev/null && break; sleep 0.5; done
  # Claim the fresh server (a throwaway admin for this scratch data only).
  code_="$(sed 's/\x1b\[[0-9;]*m//g' "$slog" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
  token="$(curl -s -m 10 -H 'Content-Type: application/json' \
    --data "{\"code\":\"$code_\",\"username\":\"smoke\",\"password\":\"smoke-$RANDOM-$RANDOM-$RANDOM\",\"return_token\":true}" \
    "$base/api/auth/setup" | jq -r '.token // empty')"
  curl -s -m 10 -o /dev/null -X POST -H "Authorization: Bearer $token" "$base/api/setup/skip"
fi

h="$(curl -sf -m 3 "$base/api/health")" || { echo "FAIL  $base/api/health"; exit 1; }
echo "server $base commit $(echo "$h" | jq -r .commit | cut -c1-7)"
[ -n "${token:-}" ] || token="$(FOREMAN__DATA_DIR="$data" "$bin" dev-token 2>/dev/null)"
[ -n "$token" ] || { echo "FAIL  no token"; exit 1; }

# get PATH → body in $out, status in $code; waits first so no site sees bursts.
get() {
  sleep 1.2
  out="$(curl -s -m 40 -o /dev/stdout -w '\n%{http_code}' -H "Authorization: Bearer $token" "$base$1")"
  code="${out##*$'\n'}"; out="${out%$'\n'*}"
}
check() { # name, condition result (0 = ok), detail
  if [ "$2" -eq 0 ]; then echo "PASS  $1  $3"; else echo "FAIL  $1  HTTP $code $(echo "$out" | head -c 200)"; fails=$((fails + 1)); fi
}

get /api/models-web/sites
n="$(echo "$out" | jq 'length' 2>/dev/null || echo 0)"
check "sites" "$([ "$code" = 200 ] && [ "$n" = 2 ]; echo $?)" "$n sites"

for site in makerworld printables; do
  get "/api/models-web/home/$site"
  rows="$(echo "$out" | jq 'length' 2>/dev/null || echo 0)"
  key="$(echo "$out" | jq -r '.[0].key // empty' 2>/dev/null)"
  check "$site home" "$([ "$code" = 200 ] && [ "$rows" -gt 0 ]; echo $?)" "$rows rows"
  if [ -n "$key" ]; then
    get "/api/models-web/feed/$site/$key"
    cards="$(echo "$out" | jq '.items | length' 2>/dev/null || echo 0)"
    check "$site feed $key" "$([ "$code" = 200 ] && [ "$cards" -gt 0 ]; echo $?)" "$cards cards"
  fi

  get "/api/models-web/categories/$site"
  cats="$(echo "$out" | jq 'length' 2>/dev/null || echo 0)"
  check "$site categories" "$([ "$code" = 200 ] && [ "$cats" -gt 0 ]; echo $?)" "$cats"

  get "/api/models-web/search/$site?query=cable%20clip"
  hits="$(echo "$out" | jq '.items | length' 2>/dev/null || echo 0)"
  id="$(echo "$out" | jq -r '[.items[] | select(.paid != true)][0].id // .items[0].id // empty' 2>/dev/null)"
  cover="$(echo "$out" | jq -r '[.items[] | .cover | select(. != null)][0] // empty' 2>/dev/null)"
  url="$(echo "$out" | jq -r '.items[0].url // empty' 2>/dev/null)"
  check "$site search" "$([ "$code" = 200 ] && [ "$hits" -gt 0 ]; echo $?)" "$hits hits, first $id"

  if [ -n "$id" ]; then
    get "/api/models-web/model/$site/$id"
    vars="$(echo "$out" | jq '.variants | length' 2>/dev/null || echo 0)"
    title="$(echo "$out" | jq -r '.card.title // empty' 2>/dev/null | head -c 50)"
    check "$site model $id" "$([ "$code" = 200 ] && [ "$vars" -gt 0 ]; echo $?)" "$vars variants ($title)"
  fi

  if [ -n "$cover" ]; then
    sleep 1.2
    ctype="$(curl -s -m 40 -o /dev/null -w '%{http_code} %{content_type}' -H "Authorization: Bearer $token" "$base$cover")"
    code="${ctype%% *}"; out="$ctype"
    check "$site image proxy" "$([ "$code" = 200 ] && [[ "$ctype" == *image/* ]]; echo $?)" "$ctype"
  fi

  if [ -n "$url" ]; then
    sleep 1.2
    out="$(curl -s -m 20 -w '\n%{http_code}' -H "Authorization: Bearer $token" -H 'content-type: application/json' \
      -d "$(jq -nc --arg u "$url" '{url: $u}')" "$base/api/models-web/resolve-url")"
    code="${out##*$'\n'}"; out="${out%$'\n'*}"
    got="$(echo "$out" | jq -r '.site + ":" + .model_id' 2>/dev/null)"
    check "$site paste link" "$([ "$code" = 200 ] && [[ "$got" == "$site:"* ]]; echo $?)" "$got"
  fi
done

get /api/models-web/makerworld/usage
check "makerworld usage" "$([ "$code" = 200 ]; echo $?)" "$(echo "$out" | jq -c '[.[] | {own, is_default, today, limit}]' 2>/dev/null)"
get /api/settings/models-web
check "models-web settings" "$([ "$code" = 200 ]; echo $?)" "default: $(echo "$out" | jq -c '.makerworld_default | if . then {label, personal, signed_in} else null end' 2>/dev/null)"
get /api/me/printables
check "printables sign-in status" "$([ "$code" = 200 ]; echo $?)" "usable: $(echo "$out" | jq -r .usable 2>/dev/null)"
get /api/models-web/health
check "site health" "$([ "$code" = 200 ]; echo $?)" "$(echo "$out" | jq -c '[.[] | {host, last_error}]' 2>/dev/null | head -c 300)"

echo "models-web smoke: $([ $fails -eq 0 ] && echo "all passed" || echo "$fails failed")"
exit $((fails > 0))
