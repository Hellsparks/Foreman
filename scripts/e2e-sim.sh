#!/usr/bin/env bash
# End-to-end print flow on Sim (Klipper simulator), only through Foreman's own API,
# along the Send dialog's path:
#   send/files -> send/check (Sim needs a spool) -> inline spool load -> check again
#   -> print now -> queue a second job -> printing -> progress moves -> finished
#   -> plate gate holds the queue -> Plate cleared -> queued job starts -> cancel it.
# Starts its own server (HEAD build) on a scratch data dir and port 9191, prints
# PASS/FAIL/SKIP per step, exits non-zero on any FAIL and always stops its server.
# Waits while Sim is busy with a print it didn't start; never touches that print.
# It only cancels the job it queued itself. Takes about 5 minutes; not in check-all.
#   bash scripts/e2e-sim.sh
# Env: E2E_PORT (9191), E2E_SIM_WAIT (seconds to wait for a busy Sim, 1800).
set -u
ROOT="$(git rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GCODE="$HERE/sim/Foreman_sim_short_square.gcode"
PORT="${E2E_PORT:-9191}"
SM_PORT=$((PORT + 1))   # its built-in Spoolman
BASE="http://127.0.0.1:$PORT"
SIM_WAIT="${E2E_SIM_WAIT:-1800}"
RUN="$ROOT/.dev-logs/scratch/e2e-sim-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$RUN/spoolman"

sim_host="$(awk '/^\[/{s=($0=="[sim]");next} s&&$1=="host"{sub(/^[^=]*=[ \t]*/,"");gsub(/"/,"");print;exit}' "$ROOT/test-printers.local.toml" 2>/dev/null)"
SIM="http://${sim_host:-10.0.0.11}:7125"

fails=0; server_pid=""; token=""; pid=""; our_file=""; our_item=""; ours_active=0; spool_loaded=0
pass() { printf 'PASS  %-22s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-22s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }
skip() { printf 'SKIP  %-22s %s\n' "$1" "${2:-}"; }

api() {  # api METHOD PATH [JSON] -> body on stdout, HTTP code in $RUN/code
  local args=(-s -m 60 -o "$RUN/body" -w '%{http_code}' -X "$1" -H "Authorization: Bearer $token")
  [[ -n "${3:-}" ]] && args+=(-H 'Content-Type: application/json' --data "$3")
  curl "${args[@]}" "$BASE$2" >"$RUN/code"
  printf '%s %s -> %s %s\n' "$1" "$2" "$(cat "$RUN/code")" "$(head -c 400 "$RUN/body")" >>"$RUN/api.log"
  cat "$RUN/body"
}
code() { cat "$RUN/code"; }
sim_state() { curl -s -m 5 "$SIM/printer/objects/query?print_stats" | jq -r '.result.status.print_stats | "\(.state) \(.filename)"'; }
status() { api GET "/api/printers/$pid/status"; }
# Klipper is printing the file Foreman sent for our queued job (Foreman reports the
# full path on the printer, Klipper the path under gcodes/).
ours_printing() { [[ -n "$our_file" && "$(sim_state)" == "printing ${our_file##*/gcodes/}" ]]; }
queue_item() { api GET /api/queue | jq -c --argjson i "$1" '[.lanes[].items[].item | select(.id == $i)][0]'; }

# wait_for SECONDS CMD... : run CMD every 3 s until it succeeds or time runs out.
wait_for() {
  local limit=$1; shift; local t0=$SECONDS
  until "$@"; do (( SECONDS - t0 > limit )) && return 1; sleep 3; done
}

finish() {
  # Our own queued job still printing on Sim (a step failed mid-print): cancel it, and
  # only if Klipper is printing the file Foreman sent for it.
  if (( ours_active )) && ours_printing; then
    echo "cleanup: cancelling our own job ($our_file)"
    local t; t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
    api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
  fi
  # Leave Sim without an active spool, as the next run expects.
  if (( spool_loaded )); then
    api POST "/api/printers/$pid/spools/unload" '{"tool":0}' >/dev/null
    [[ "$(code)" == 2* ]] && pass spool-unload || fail spool-unload "HTTP $(code): $(head -c 200 "$RUN/body")"
  fi
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$server_pid" 2>/dev/null && { kill -9 "$server_pid" 2>/dev/null; fail server-stop "had to kill -9"; } \
      || pass server-stop "pid $server_pid"
  fi
  echo "logs: $RUN"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}
trap finish EXIT
trap 'exit 130' INT TERM

# --- Sim free -----------------------------------------------------------------------
sim_free() { local s; s="$(sim_state)"; [[ -n "$s" && "$s" != printing* && "$s" != paused* && "$s" != null* ]]; }
if sim_free; then
  pass sim-free "$(sim_state)"
else
  echo "Sim is busy ($(sim_state)); waiting up to ${SIM_WAIT}s, not touching it"
  if wait_for "$SIM_WAIT" sim_free; then pass sim-free "after waiting: $(sim_state)"
  else fail sim-free "still busy after ${SIM_WAIT}s: $(sim_state)"; exit 1; fi
fi

# --- Server on a scratch data dir ----------------------------------------------------
curl -s -m 1 "$BASE/api/health" >/dev/null && { fail server-up "port $PORT already in use"; exit 1; }
cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && { fail build; exit 1; }
FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT="$SM_PORT" \
  setsid "$BIN" >"$RUN/server.log" 2>&1 </dev/null &
server_pid=$!
head="$(git -C "$ROOT" rev-parse --short HEAD)"
health_ok() { curl -sf -m 1 "$BASE/api/health" >"$RUN/health" 2>/dev/null; }
if wait_for 60 health_ok && grep -q "$head" "$RUN/health"; then pass server-up "commit $head, port $PORT"
else fail server-up "$(cat "$RUN/health" 2>/dev/null) (HEAD $head)"; exit 1; fi

setup_code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$setup_code\",\"username\":\"e2e\",\"password\":\"e2e-sim-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] && pass admin-setup || { fail admin-setup "setup code '$setup_code'"; exit 1; }

# --- Fixtures: Sim printer, a PLA spool, the test file --------------------------------
pid="$(api POST /api/printers "{\"name\":\"Sim\",\"firmware\":\"moonraker\",\"primary_url\":\"$SIM\",\"api_key\":null,\"serial_number\":null,\"access_code\":null,\"tags\":[],\"sort_order\":null}" | jq -r '.id // empty')"
api PUT "/api/printers/$pid" '{"auto_start_from_queue":true,"plate_clear":true}' >/dev/null
sm() {  # sm PATH JSON: POST to this server's built-in Spoolman
  curl -s -m 10 -H 'Content-Type: application/json' --data "$2" "http://127.0.0.1:$SM_PORT$1" | tee -a "$RUN/api.log"
}
fil="$(sm /api/v1/filament '{"name":"E2E PLA","material":"PLA","density":1.24,"diameter":1.75,"weight":1000}' | jq -r '.id // empty')"
spool="$(sm /api/v1/spool "{\"filament_id\":${fil:-0},\"remaining_weight\":1000}" | jq -r '.id // empty')"
file_id="$(curl -s -m 30 -H "Authorization: Bearer $token" -F "file=@$GCODE" "$BASE/api/library/upload?path=" | jq -r '.entries[0].id // empty')"
if [[ -n "$pid" && -n "$spool" && -n "$file_id" ]]; then pass fixtures "printer $pid, spool $spool, file $file_id"
else fail fixtures "printer '$pid' spool '$spool' file '$file_id'"; exit 1; fi

online() { [[ "$(status | jq -r '.state')" == idle ]]; }
wait_for 60 online && pass sim-online "idle" || { fail sim-online "$(status | jq -c '{state}')"; exit 1; }

# The spool steps need a [spoolman] section in Sim's moonraker.conf (Foreman sets the
# active spool there). A spool left active by an earlier run is unloaded first.
active="$(curl -s -m 5 "$SIM/server/spoolman/spool_id" | jq -r 'if .result then (.result.spool_id // "none") else "no-section" end')"
case "$active" in
  no-section) fail sim-spoolman "Sim's moonraker.conf has no [spoolman] section"; exit 1 ;;
  none) pass sim-spoolman "no active spool" ;;
  *) api POST "/api/printers/$pid/spools/unload" '{"tool":0}' >/dev/null
     pass sim-spoolman "unloaded leftover active spool $active (HTTP $(code))" ;;
esac

# --- Send dialog: file step, printer step, inline spool load --------------------------
files="$(api GET '/api/send/files?q=Foreman_sim_short_square&limit=12')"
if ! jq -e . <<<"$files" >/dev/null 2>&1; then skip send-files "no /api/send/files on this build"
elif jq -e --argjson f "$file_id" 'any(.[]; .entry.id == $f)' <<<"$files" >/dev/null; then
  pass send-files "$(jq -c --argjson f "$file_id" '.[] | select(.entry.id == $f) | {now, fix}' <<<"$files")"
else fail send-files "$(head -c 300 <<<"$files")"; fi

sim_row() { api GET "/api/send/check/$file_id" | jq -c --argjson p "$pid" '.[] | select(.printer_id == $p) | {verdict, group, reason}'; }
row="$(sim_row)"
if jq -e '(.group // "") == "fix" or (.verdict | tostring | test("no_spool|material"))' <<<"$row" >/dev/null; then
  pass check-needs-spool "$row"
else fail check-needs-spool "$row"; fi

cand="$(api GET "/api/printers/$pid/spools/candidates?tool=0" | jq -r '[.[] | select(.blocked | not) | .spool.id][0] // empty')"
load="$(api POST "/api/printers/$pid/spools/load" "{\"tool\":0,\"spool_id\":${cand:-0},\"override_reason\":null}")"
if [[ "$(code)" == 2* && "$cand" == "$spool" ]]; then spool_loaded=1; pass spool-load "spool $cand on tool 0"
else fail spool-load "candidate '$cand', HTTP $(code): $(head -c 300 <<<"$load")"; fi

row="$(sim_row)"
if jq -e '(.group // "now") == "now" and (.verdict | tostring | test("ready|plate"))' <<<"$row" >/dev/null; then
  pass check-ready "$row"
else fail check-ready "$row"; fi

# --- Print now + queue a second job ----------------------------------------------------
r="$(api POST /api/send "{\"file_id\":$file_id,\"printer_id\":$pid,\"mode\":\"print_now\",\"plate_confirm\":true,\"accept_manual_swaps\":false}")"
if [[ "$(code)" == 2* ]] && jq -e '.ok' <<<"$r" >/dev/null; then pass send-print-now "$(jq -r '.message' <<<"$r")"
else fail send-print-now "HTTP $(code): $(head -c 300 <<<"$r")"; exit 1; fi

r="$(api POST /api/send "{\"file_id\":$file_id,\"printer_id\":$pid,\"mode\":\"queue\",\"accept_manual_swaps\":false}")"
our_item="$(jq -r '.queue.item_id // empty' <<<"$r")"
[[ -n "$our_item" ]] && pass send-queue "item $our_item" || fail send-queue "HTTP $(code): $(head -c 300 <<<"$r")"

# --- Job 1: printing, progress, finished ---------------------------------------------
printing() { [[ "$(status | jq -r '.state')" == printing ]]; }
if wait_for 180 printing; then
  first_file="$(status | jq -r '.filename')"
  pass printing "$first_file; klipper: $(sim_state)"
else fail printing "$(status | jq -c '{state, print_end, print_message}')"; exit 1; fi

p1="$(status | jq -r '.progress // 0')"
moved() { local p; p="$(status | jq -r '.progress // 0')"; awk -v a="$p1" -v b="$p" 'BEGIN{exit !(b > a)}'; }
if wait_for 120 moved; then pass progress-moves "$p1 -> $(status | jq -r '.progress')"
else fail progress-moves "stuck at $p1"; fi

finished() { [[ "$(status | jq -r '"\(.state) \(.print_end)"')" == "idle complete" ]]; }
if wait_for 400 finished; then pass finished "klipper: $(sim_state)"
else fail finished "$(status | jq -c '{state, print_end, progress}')"; exit 1; fi

sleep 5
plate="$(api GET /api/printers | jq -r --argjson p "$pid" '.[] | select(.id == $p) | .plate_clear')"
q2="$(queue_item "$our_item" | jq -r '.status')"
if [[ "$plate" == false && "$q2" == waiting ]]; then pass plate-gate-holds "plate_clear false, item $our_item waiting"
else fail plate-gate-holds "plate_clear $plate, item $our_item $q2"; fi

# --- Plate cleared -> next queued job starts -----------------------------------------
api POST "/api/printers/$pid/plate-cleared" >/dev/null
[[ "$(code)" == 2* ]] && pass plate-cleared "HTTP $(code)" || fail plate-cleared "HTTP $(code): $(cat "$RUN/body")"

next_started() { [[ "$(queue_item "$our_item" | jq -r '.status')" == printing ]] && printing; }
if wait_for 180 next_started; then
  ours_active=1
  our_file="$(status | jq -r '.filename')"
  pass next-job-starts "item $our_item printing $our_file"
else fail next-job-starts "item: $(queue_item "$our_item" | jq -c '{status, error}'), printer: $(status | jq -c '{state}')"; exit 1; fi

# --- Cancel it: only our own job --------------------------------------------------------
sleep 5
if ! ours_printing || [[ "$(queue_item "$our_item" | jq -r '.status')" != printing ]]; then
  fail cancel "Sim is not printing our job ($(sim_state)); not touching it"; exit 1
fi
t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
# A cancelled item leaves the queue board; its job in history says how it ended.
our_job() { api GET "/api/jobs?printer_id=$pid&outcome=all&limit=20" | jq -c --argjson i "$our_item" '[.jobs[] | select(.queue_item_id == $i)][0] | {id, end}'; }
cancelled() { [[ "$(status | jq -r '.print_end')" == cancelled && "$(our_job | jq -r '.end')" == cancelled ]]; }
if wait_for 90 cancelled; then
  ours_active=0
  pass cancel "job $(our_job); klipper: $(sim_state)"
else fail cancel "printer: $(status | jq -c '{state, print_end}'), job: $(our_job)"; fi

jobs="$(api GET "/api/jobs?printer_id=$pid&outcome=all&limit=20" | jq -c '[.jobs[] | .end] | sort')"
[[ "$jobs" == '["cancelled","complete"]' ]] && pass job-history "$jobs" || fail job-history "$jobs"
