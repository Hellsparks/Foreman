#!/usr/bin/env bash
# Settings → Printers → PrusaLink login, checked headless against MK4-emu:
# a scratch server (own data dir, port 9193) adds MK4-emu with its password, then
# scripts/prusalink-settings-check.cjs drives the settings form (masked password, Test
# login with whichever is filled in, save keeps the password). Read-only on the printer
# (status reads only). The login goes to the server on stdin, never argv or the log.
#
#   bash scripts/prusalink-settings-check.sh
# Output: PASS/FAIL lines; screenshots in .dev-logs/prusalink-settings/.
set -u
ROOT="$(git rev-parse --show-toplevel)"
source "$ROOT/scripts/lib-nice.sh"
PORT="${CHECK_PORT:-9193}"
BASE="http://127.0.0.1:$PORT"
RUN="$ROOT/.dev-logs/scratch/prusalink-settings-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
TOML="$ROOT/test-printers.local.toml"
mkdir -p "$RUN/data" "$RUN/spoolman"
val() { awk -v s="[$1]" -v k="$2" '/^\[/{in_s=($0==s);next} in_s&&$1==k{sub(/^[^=]*=[ \t]*/,"");gsub(/^"|"$/,"");print;exit}' "$TOML"; }

curl -s -m 1 "$BASE/api/health" >/dev/null && { echo "FAIL port $PORT in use"; exit 1; }
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && exit 1
FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_PORT=$((PORT + 1)) setsid "$BIN" >"$RUN/server.log" 2>&1 </dev/null &
server_pid=$!
trap 'kill -- -"$server_pid" 2>/dev/null || kill "$server_pid" 2>/dev/null; wait "$server_pid" 2>/dev/null' EXIT
for _ in $(seq 1 120); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done

code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$code\",\"username\":\"check\",\"password\":\"check-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] || { echo "FAIL admin setup"; exit 1; }

jq -nc --arg h "$(val mk4-emu url)" --arg u "$(val mk4-emu user)" --arg p "$(val mk4-emu password)" \
  '{name: "MK4-emu", firmware: "prusalink", host: $h, username: $u, access_code: $p}' |
  curl -s -m 60 -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    --data @- "$BASE/api/setup/printers" >"$RUN/add.json"
pid="$(jq -r '.printer.id // empty' "$RUN/add.json")"
[[ -n "$pid" ]] && echo "PASS add MK4-emu (id $pid)" || { echo "FAIL add: $(jq -c '.error // .' "$RUN/add.json" | head -c 200)"; exit 1; }

# The password itself must not come back from any printer answer.
pw="$(val mk4-emu password)"
for p in "/api/printers" ; do
  curl -s -m 10 -H "Authorization: Bearer $token" "$BASE$p" >"$RUN/list.json"
  if grep -qF -- "$pw" "$RUN/list.json" "$RUN/add.json"; then echo "FAIL $p shows the password in full"
  else echo "PASS $p masks the password: $(jq -r --argjson i "$pid" '.[] | select(.id == $i) | .access_code' "$RUN/list.json")"; fi
done

# The browser check gets the password on stdin (for typing it into the form).
printf '%s' "$pw" | BASE="$BASE" TOKEN="$token" PRINTER_ID="$pid" OUT="$ROOT/.dev-logs/prusalink-settings" \
  node "$ROOT/scripts/prusalink-settings-check.cjs"
rc=$?
grep -qF -- "$pw" "$RUN/server.log" && { echo "FAIL server log contains the password"; rc=1; }
exit $rc
