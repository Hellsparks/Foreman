#!/usr/bin/env bash
# Headless check of the Models section (doc 24) against the REAL MakerWorld and Printables,
# read-only: home rows, a search, a model inspector, a pasted link, Settings → Model sites
# and the MakerWorld default, on desktop and phone. No import, no sign-in, no download.
#
#   bash scripts/models-ui-check.sh
#
# Build first (cargo check-all). Starts the debug server on 9190 with a fresh data folder
# in .dev-logs/scratch/models-ui-data (own Spoolman port 7914), claims it with a throwaway
# admin, runs scripts/models-ui-shots.cjs and stops the server. Shots: .dev-logs/models-ui/.
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/lib-nice.sh" 2>/dev/null || NICE=(nice -n 19)
bin="$root/target/debug/foreman-server"
port=9190
sm_port=7914
base="http://127.0.0.1:$port"
data="$root/.dev-logs/scratch/models-ui-data"
out="$root/.dev-logs/models-ui"
pid=""

[ -x "$bin" ] || { echo "FAIL  no debug server binary (run cargo check-all)"; exit 1; }
for p in $port $sm_port; do
  if ss -ltnH "sport = :$p" | grep -q .; then echo "FAIL  port $p is in use"; exit 1; fi
done
rm -rf "$data" "$out"; mkdir -p "$data/spoolman" "$out"
slog="$data/server.log"
FOREMAN__PORT=$port FOREMAN__HOST=127.0.0.1 FOREMAN__DATA_DIR="$data" \
  FOREMAN_CONFIG_FILE="$data/config.toml" SPOOLMAN_DIR_DATA="$data/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT=$sm_port \
  "$bin" >"$slog" 2>&1 </dev/null &
pid=$!
trap '[ -n "$pid" ] && kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null' EXIT
for _ in $(seq 1 60); do curl -sf -m 1 "$base/api/health" >/dev/null && break; sleep 0.5; done
h="$(curl -sf -m 3 "$base/api/health")" || { echo "FAIL  $base/api/health"; exit 1; }
echo "server $base commit $(echo "$h" | jq -r .commit | cut -c1-7)"

code_="$(sed 's/\x1b\[[0-9;]*m//g' "$slog" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$code_\",\"username\":\"shots\",\"password\":\"shots-$RANDOM-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$base/api/auth/setup" | jq -r '.token // empty')"
[ -n "$token" ] || { echo "FAIL  could not claim the scratch server"; exit 1; }
curl -s -m 10 -o /dev/null -X POST -H "Authorization: Bearer $token" "$base/api/setup/skip"

BASE="$base" TOKEN="$token" OUT="$out" "${NICE[@]}" node "$root/scripts/models-ui-shots.cjs"
rc=$?
echo "models-ui-check: exit $rc; server stopped; shots in $out"
exit "$rc"
