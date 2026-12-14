#!/usr/bin/env bash
# End-to-end print flow on a test printer, only through Foreman's own API, along the
# Send dialog's path:
#   send/files -> send/check (needs a spool) -> inline spool load -> check again
#   -> print now -> queue a second job -> printing -> progress moves -> finished
#   -> plate gate holds the queue -> Plate cleared -> queued job starts -> cancel it
#   -> filament: who deducted what.
# Starts its own server (HEAD build) on a scratch data dir and port 9191, prints
# PASS/FAIL/SKIP per step, exits non-zero on any FAIL and always stops its server.
# Waits while the printer is busy with a print it didn't start; never touches that
# print. It only cancels the job it queued itself. About 5 minutes; not in check-all.
#   bash scripts/e2e-sim.sh                         Sim (Klipper simulator)
#   bash scripts/e2e-sim.sh octoprint-sim           OctoPrint-sim, OctoPrint-Spoolman off:
#                                                   Foreman deducts the file's estimate
#   bash scripts/e2e-sim.sh octoprint-sim --plugin  OctoPrint-Spoolman on, pointed at this
#                                                   run's Spoolman: OctoPrint reports, Foreman
#                                                   doesn't deduct
#   bash scripts/e2e-sim.sh mk4-emu                 MK4-emu (PrusaLink, Prusa firmware in an
#                                                   emulator): Foreman deducts the file's
#                                                   estimate; slow, so longer waits. Paired
#                                                   with Foreman Connect (connect-mk4-emu.sh
#                                                   --serve): also console, temps and its
#                                                   dialogs answered through Foreman; the
#                                                   run borrows the dev server's port
#   bash scripts/e2e-sim.sh ender3-sim              Ender3-sim (Marlin over TCP, real time):
#                                                   Foreman streams the file and deducts what
#                                                   it counted (foreman_stream)
# OctoPrint-sim's plugin state is put back as it was when the run ends.
# Env: E2E_PORT (9191), E2E_SIM_WAIT (seconds to wait for a busy printer, 1800),
# E2E_LISTEN_HOST (mk4-emu over Connect: the settings file's host address, see below).
set -u
ROOT="$(git rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$HERE/lib-nice.sh"
GCODE="$HERE/sim/Foreman_sim_short_square.gcode"
PRINTER="${1:-sim}"
PLUGIN=0; [[ "${2:-}" == --plugin ]] && PLUGIN=1
case "$PRINTER" in
  sim | octoprint-sim | mk4-emu | ender3-sim) ;;
  *) echo "usage: $0 [sim | octoprint-sim [--plugin] | mk4-emu | ender3-sim]" >&2; exit 2 ;;
esac
(( PLUGIN )) && [[ "$PRINTER" != octoprint-sim ]] && { echo "--plugin is for octoprint-sim" >&2; exit 2; }
# OctoPrint's virtual printer runs moves almost instantly: its file dwells per layer.
[[ "$PRINTER" == octoprint-sim ]] && GCODE="$HERE/sim/Foreman_sim_slow_square.gcode"
# The emulated MK4 is slow: the smallest file, and every wait SLOW times longer.
SLOW=1
[[ "$PRINTER" == mk4-emu ]] && { GCODE="$HERE/sim/Foreman_mk4_tiny.gcode"; SLOW=4; }
# Ender3-sim runs Marlin in real time, heating included: the smallest file, longer waits.
[[ "$PRINTER" == ender3-sim ]] && { GCODE="$HERE/sim/Foreman_ender3_tiny.gcode"; SLOW=3; }
GNAME="$(basename "$GCODE" .gcode)"
PORT="${E2E_PORT:-9191}"
SM_PORT=$((PORT + 1))   # its built-in Spoolman
# OctoPrint-Spoolman calls back into Foreman's Spoolman from the LAN: use Foreman's
# standard Spoolman port (the one a LAN firewall is opened for), if it is free.
if (( PLUGIN )); then
  SM_PORT="${E2E_SM_PORT:-7912}"
  if curl -s -m 2 -o /dev/null "http://127.0.0.1:$SM_PORT/api/v1/health"; then
    echo "port $SM_PORT is in use (a Spoolman/Foreman is running); stop it or set E2E_SM_PORT" >&2
    exit 2
  fi
fi
BASE="http://127.0.0.1:$PORT"
SIM_WAIT="${E2E_SIM_WAIT:-1800}"
RUN="$ROOT/.dev-logs/scratch/e2e-$PRINTER$( ((PLUGIN)) && echo -plugin)-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$RUN/spoolman"

TOML="$ROOT/test-printers.local.toml"
val() { awk -v s="[$1]" -v k="$2" '/^\[/{in_s=($0==s);next} in_s&&$1==k{sub(/^[^=]*=[ \t]*/,"");gsub(/^"|"$/,"");print;exit}' "$TOML" 2>/dev/null; }
sim_host="$(val sim host)"
SIM="http://${sim_host:-10.0.0.11}:7125"
OCTO="$(val octoprint-sim url)"
OCTO_KEY="$(val octoprint-sim api_key)"
if [[ "$PRINTER" == octoprint-sim && ( -z "$OCTO" || -z "$OCTO_KEY" ) ]]; then
  echo "no [octoprint-sim] url/api_key in test-printers.local.toml" >&2; exit 2
fi
MK4="$(val mk4-emu url)"
if [[ "$PRINTER" == mk4-emu && ( -z "$MK4" || -z "$(val mk4-emu password)" ) ]]; then
  echo "no [mk4-emu] url/password in test-printers.local.toml" >&2; exit 2
fi
# MK4-emu paired with Foreman Connect (bash scripts/connect-mk4-emu.sh --serve made the
# settings file it loaded): this run takes over the file's port on the LAN for its own
# server (the dev server there is stopped and started again at the end), pairs with
# the printer's own token, and answers the dialogs on its screen through Connect.
CONNECT_INI=""
if [[ "$PRINTER" == mk4-emu ]]; then
  CONNECT_INI="$(find "$ROOT/.dev-logs/scratch/connect-ini" -name prusa_printer_settings.ini 2>/dev/null | head -1)"
fi
ini_val() { awk -F' *= *' -v k="$1" '$1==k{print $2; exit}' "$CONNECT_INI"; }
if [[ -n "$CONNECT_INI" ]]; then
  PORT="$(ini_val port)"; SM_PORT=$((PORT + 1)); BASE="http://127.0.0.1:$PORT"
fi
dev_stopped=0; dialogs_answered=0
ENDER="$(val ender3-sim host):$(val ender3-sim port)"
if [[ "$PRINTER" == ender3-sim && "$ENDER" == ":" ]]; then
  echo "no [ender3-sim] host/port in test-printers.local.toml" >&2; exit 2
fi

fails=0; server_pid=""; token=""; pid=""; our_file=""; our_item=""; ours_active=0; spool_loaded=0
plugin_before=""; push_pid=""
pass() { printf 'PASS  %-22s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-22s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }
skip() { printf 'SKIP  %-22s %s\n' "$1" "${2:-}"; }

# Printer records carry their API key: never into the log.
redact() { sed -E 's/"(api_key|access_code)":"[^"]*"/"\1":"***"/g'; }
api() {  # api METHOD PATH [JSON] -> body on stdout, HTTP code in $RUN/code
  local args=(-s -m 60 -o "$RUN/body" -w '%{http_code}' -X "$1" -H "Authorization: Bearer $token")
  [[ -n "${3:-}" ]] && args+=(-H 'Content-Type: application/json' --data "$3")
  curl "${args[@]}" "$BASE$2" >"$RUN/code"
  printf '%s %s -> %s %s\n' "$1" "$2" "$(cat "$RUN/code")" "$(head -c 400 "$RUN/body" | redact)" >>"$RUN/api.log"
  cat "$RUN/body"
}
code() { cat "$RUN/code"; }
octo() {  # octo PATH: GET from OctoPrint-sim (key through a pipe, not argv)
  curl -s -m 5 -K <(printf 'header = "X-Api-Key: %s"\n' "$OCTO_KEY") "$OCTO$1"
}
prusa() {  # prusa PATH: GET from MK4-emu with Digest (login through a pipe, not argv)
  curl -s -m 10 --digest -K <(printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)") "$MK4$1"
}
# "<state> <file>" on the printer itself: printing / paused / standby / complete…
host_state() {
  if [[ "$PRINTER" == sim ]]; then
    curl -s -m 5 "$SIM/printer/objects/query?print_stats" | jq -r '.result.status.print_stats | "\(.state) \(.filename)"'
  elif [[ "$PRINTER" == mk4-emu ]]; then
    # PrusaLink: printer state, and the job's file (long name) under the USB root.
    local st job file
    st="$(prusa /api/v1/status | jq -r '.printer.state // "null" | ascii_downcase')"
    job="$(prusa /api/v1/job)"
    file="$(jq -r '.file.display_path // ((.file.path // "") + "/" + (.file.display_name // "")) | sub("^/usb/"; "")' <<<"${job:-null}" 2>/dev/null)"
    echo "$st ${file:-null}"
  elif [[ "$PRINTER" == ender3-sim ]]; then
    # Marlin over TCP has no job of its own: whoever streams it is the job. Once this
    # run's Foreman holds the link, its status is the printer's; before that, a heater
    # with a target means someone else is using the printer.
    if [[ -n "$pid" ]]; then
      status | jq -r '"\(.state) \(.filename)"'
    else
      local t; t="$(bash "$HERE/marlin-tcp-send.sh" --wait 1 M105 | grep -oE '(T|B):[0-9.]+ /[0-9.]+' | tr '\n' ' ')"
      if [[ -z "$t" ]]; then echo "null"
      elif grep -qE '/[1-9]' <<<"$t"; then echo "busy heaters on: $t"
      else echo "idle $t"; fi
    fi
  else
    octo /api/job | jq -r '"\(.state | ascii_downcase) \(.job.file.path)"'
  fi
}
status() { api GET "/api/printers/$pid/status"; }
# The printer is printing the file Foreman sent for our queued job (Foreman reports
# the full path on Klipper, Klipper the path under gcodes/; OctoPrint its own path).
ours_printing() { [[ -n "$our_file" && "$(host_state)" == "printing ${our_file##*/gcodes/}" ]]; }
# Our job is on the printer, running or stopped mid-print (paused, or PrusaLink's
# ATTENTION: a dialog on the printer's screen). For cleanup only.
ours_running() {
  local s; s="$(host_state)"
  [[ -n "$our_file" && "${s#* }" == "${our_file##*/gcodes/}" && "${s%% *}" =~ ^(printing|paused|attention)$ ]]
}
queue_item() { api GET /api/queue | jq -c --argjson i "$1" '[.lanes[].items[].item | select(.id == $i)][0]'; }

# wait_for SECONDS CMD... : run CMD every 3 s until it succeeds or time runs out.
# Once the printer is set up (watch_waiting=1), it also stops at once when Foreman
# reports the printer waiting for an answer on its own screen; $stuck says why.
watch_waiting=0; stuck=""
# Foreman Connect: the e2e (only the e2e; the product never answers a printer dialog
# by itself) answers exactly two expected MK4-emu dialogs, each with "Ok", logged:
#   13805  print-start filament check (the file's filament isn't loaded on the
#          printer; "Ok" = print anyway), only while a start is awaited (start_window=1).
#   13828  "Hotend fan not spinning": an emulator artifact (the emulated fan reports no
#          RPM), shows up a few seconds into the print; any time.
# Any other dialog, or 13805 outside a start, is NOT answered: the run stops and
# reports its id, code, title, text and buttons.
# Returns 0 answered, 1 no dialog, 3 unexpected dialog ($stuck says which).
# Seconds a Connect dialog may lag behind the poll's ATTENTION (see wait_for).
DIALOG_GRACE=20
start_window=0
answer_dialog() {
  [[ -n "$CONNECT_INI" ]] || return 1
  local d shown code why
  d="$(status | jq -c '.dialog // empty')"
  [[ -n "$d" ]] || return 1
  shown="$(jq -c '{id, code, title, text, buttons}' <<<"$d")"
  code="$(jq -r '.code // ""' <<<"$d")"
  why=""
  if jq -e '.buttons | index("Ok")' <<<"$d" >/dev/null; then
    if [[ "$code" == 13805 ]] && (( start_window )); then why="print-start filament check"
    elif [[ "$code" == 13828 ]]; then why="hotend fan warning, MK4-emu artifact"; fi
  fi
  if [[ -z "$why" ]]; then
    printf '%s  %s -> not answered (unexpected)\n' "$(date +%T)" "$shown" >>"$RUN/dialogs.log"
    stuck="unexpected dialog on the printer's screen, not answered: $shown"
    return 3
  fi
  api POST "/api/printers/$pid/commands/dialog" "$(jq -c '{dialog_id: .id, button: "Ok"}' <<<"$d")" >/dev/null
  printf '%s  %s -> Ok (HTTP %s): expected %s (%s) answered by the e2e\n' \
    "$(date +%T)" "$shown" "$(code)" "$code" "$why" >>"$RUN/dialogs.log"
  [[ "$(code)" == 2* ]] && dialogs_answered=$((dialogs_answered + 1))
  [[ "$code" == 13828 ]] && fan_warned=1
  sleep 2
}
# The emulator can stay paused after its fan warning is answered. A person would press
# Resume; so does the e2e, only after such a warning, with no dialog up, and at most
# MAX_RESUMES times. Logged with the dialogs.
fan_warned=0; resumes=0; paused_since=""; MAX_RESUMES=15
resume_after_fan_warning() {
  (( fan_warned && resumes < MAX_RESUMES )) || return 0
  if [[ "$(status | jq -r '.state')" != paused ]]; then paused_since=""; return 0; fi
  [[ -z "$paused_since" ]] && paused_since=$SECONDS
  (( SECONDS - paused_since >= DIALOG_GRACE )) || return 0
  api POST "/api/printers/$pid/commands/resume" '{}' >/dev/null
  resumes=$((resumes + 1)); paused_since=""; fan_warned=0
  printf '%s  paused after the fan warning, no dialog -> Resume (HTTP %s)\n' "$(date +%T)" "$(code)" >>"$RUN/dialogs.log"
}
wait_for() {
  local limit=$1; shift; local t0=$SECONDS rc waiting_since=""
  until "$@"; do
    rc=1
    (( watch_waiting )) && { answer_dialog; rc=$?; }
    if (( rc == 3 )); then
      return 2
    elif (( rc == 0 )); then
      waiting_since=""
    elif (( watch_waiting )) && [[ "$(status | jq -r '.waiting_at_printer // false')" == true ]]; then
      # Over Connect, PrusaLink's poll can report ATTENTION before the dialog's
      # event arrives: give the dialog DIALOG_GRACE seconds to show up.
      [[ -z "$waiting_since" ]] && waiting_since=$SECONDS
      if [[ -z "$CONNECT_INI" ]] || (( SECONDS - waiting_since >= DIALOG_GRACE )); then
        stuck="waiting at the printer: $(status | jq -c '{state, display_message, dialog}'); printer: $(host_state)"
        return 2
      fi
    fi
    (( watch_waiting && rc == 1 )) && resume_after_fan_warning
    (( SECONDS - t0 > limit )) && return 1
    sleep 3
  done
}
# A started print must be printing within START_LIMIT seconds, else stop the run.
START_LIMIT=60
wait_start() {
  start_window=1
  wait_for "$START_LIMIT" "$@" && { start_window=0; return 0; }
  local rc=$?
  start_window=0
  [[ -z "$stuck" ]] && stuck="not printing ${START_LIMIT} s after the start: $(status | jq -c '{state, print_end, print_message, display_message}'); printer: $(host_state)"
  return "$rc"
}

finish() {
  # Our own queued job still printing on Sim (a step failed mid-print): cancel it, and
  # only if Klipper is printing the file Foreman sent for it.
  if (( ours_active )) && ours_running; then
    echo "cleanup: cancelling our own job ($our_file)"
    local t; t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
    api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
  fi
  # Leave the printer without an active spool, as the next run expects.
  if (( spool_loaded )); then
    api POST "/api/printers/$pid/spools/unload" '{"tool":0}' >/dev/null
    [[ "$(code)" == 2* ]] && pass spool-unload || fail spool-unload "HTTP $(code): $(head -c 200 "$RUN/body")"
  fi
  # OctoPrint-sim's Spoolman plugin back as it was.
  if [[ -n "$plugin_before" ]]; then
    read -r was_on was_url was_sel <<<"$plugin_before"
    if [[ "$was_on" == true ]]; then
      bash "$HERE/octoprint-sim-plugin.sh" set on "$was_url" "$was_sel" >/dev/null
    else
      bash "$HERE/octoprint-sim-plugin.sh" set off >/dev/null
    fi
    now="$(bash "$HERE/octoprint-sim-plugin.sh" state)"
    [[ "$now" == "$plugin_before" ]] && pass plugin-restored "$now" || fail plugin-restored "was '$plugin_before', now '$now'"
  fi
  [[ -n "$push_pid" ]] && kill "$push_pid" 2>/dev/null
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$server_pid" 2>/dev/null && { kill -9 "$server_pid" 2>/dev/null; fail server-stop "had to kill -9"; } \
      || pass server-stop "pid $server_pid"
  fi
  # The dev server this run stopped for MK4-emu's Connect port: back up.
  if (( dev_stopped )); then
    back="$(bash "$HERE/server-restart.sh" 2>&1)"
    grep -q '"status":"ok"' <<<"$back" && pass dev-server-back "$(jq -r '.commit[0:7]' <<<"$(tail -n 1 <<<"$back")" 2>/dev/null) on :9090" || fail dev-server-back "$back"
  fi
  echo "logs: $RUN"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}
trap finish EXIT
trap 'exit 130' INT TERM

# --- Printer free -------------------------------------------------------------------
printer_free() {
  local s; s="$(host_state)"
  [[ -n "$s" && "$s" != printing* && "$s" != paus* && "$s" != cancelling* && "$s" != finishing* \
    && "$s" != starting* && "$s" != resuming* && "$s" != null* && "$s" != busy* && "$s" != attention* ]]
}
if printer_free; then
  pass printer-free "$PRINTER: $(host_state)"
elif [[ "$(host_state)" == attention* ]]; then
  # Waiting for an answer on its screen: nothing moves until someone answers there.
  fail printer-free "waiting for an answer on the printer's screen: $(host_state); not touching it"; exit 1
else
  echo "$PRINTER is busy ($(host_state)); waiting up to ${SIM_WAIT}s, not touching it"
  if wait_for "$SIM_WAIT" printer_free; then pass printer-free "after waiting: $(host_state)"
  else fail printer-free "still busy after ${SIM_WAIT}s: $(host_state)"; exit 1; fi
fi

# --- OctoPrint-Spoolman: off, or on and pointed at this run's Spoolman ----------------
SM_HOST=127.0.0.1
if [[ "$PRINTER" == octoprint-sim ]]; then
  plugin_before="$(bash "$HERE/octoprint-sim-plugin.sh" state)"
  if (( PLUGIN )); then
    # OctoPrint-sim reaches this machine's Spoolman on its LAN address.
    octo_host="$(sed -E 's#^[a-z]+://([^:/]+).*#\1#' <<<"$OCTO")"
    lan_ip="$(ip -4 route get "$octo_host" 2>/dev/null | awk '{for(i=1;i<NF;i++) if($i=="src"){print $(i+1); exit}}')"
    [[ -n "$lan_ip" ]] || { fail plugin-setup "no route to $octo_host"; exit 1; }
    SM_HOST=0.0.0.0
    PLUGIN_URL="http://$lan_ip:$SM_PORT"
    if bash "$HERE/octoprint-sim-plugin.sh" set on "$PLUGIN_URL" '{"0":{"spoolId":null}}' | grep -q true; then
      pass plugin-setup "OctoPrint-Spoolman on -> $PLUGIN_URL"
    else fail plugin-setup "$(bash "$HERE/octoprint-sim-plugin.sh" state)"; exit 1; fi
  else
    if bash "$HERE/octoprint-sim-plugin.sh" set off | grep -qE "false|missing"; then
      pass plugin-setup "OctoPrint-Spoolman off"
    else fail plugin-setup "$(bash "$HERE/octoprint-sim-plugin.sh" state)"; exit 1; fi
  fi
fi

# --- Server on a scratch data dir ----------------------------------------------------
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && { fail build; exit 1; }
LISTEN=127.0.0.1
# This repo's dev server (scripts/server-restart.sh) steps aside for the run, and is
# started again at the end:
#  - MK4-emu over Connect: the printer calls the settings file's port on the LAN, so
#    this run's server takes that port;
#  - Ender3-sim takes one TCP client at a time: a dev server with it as a printer
#    reconnects and drops this run's stream (seen 2026-12-05: "closed by the printer
#    at line 2 of 26").
[[ -n "$CONNECT_INI" ]] && LISTEN=0.0.0.0
# E2E_LISTEN_HOST: bind (and call) only this LAN address, so that a server you keep on
# 127.0.0.1 with the same port can stay up during the run.
[[ -n "${E2E_LISTEN_HOST:-}" ]] && { LISTEN="$E2E_LISTEN_HOST"; BASE="http://$LISTEN:$PORT"; }
if [[ -n "$CONNECT_INI" || "$PRINTER" == ender3-sim ]] && pgrep -f "^$BIN\$" >/dev/null; then
  pkill -f "^$BIN\$"; dev_stopped=1
  for _ in $(seq 1 20); do pgrep -f "^$BIN\$" >/dev/null || break; sleep 0.5; done
  echo "dev server stopped for this run (started again at the end)"
fi
curl -s -m 1 "$BASE/api/health" >/dev/null && { fail server-up "port $PORT already in use"; exit 1; }
# A stand-in push service + phone for the notification steps (Sim only).
PUSH_ORIGIN=""
if [[ "$PRINTER" == sim ]]; then
  PUSH_ORIGIN="http://127.0.0.1:$((PORT + 5))"
  node "$HERE/sim/push-mock.mjs" "$((PORT + 5))" "$RUN" >"$RUN/push-mock.log" 2>&1 &
  push_pid=$!
fi
FOREMAN_PUSH_TEST_ORIGIN="$PUSH_ORIGIN" \
FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST="$LISTEN" \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
  SPOOLMAN_HOST="$SM_HOST" SPOOLMAN_PORT="$SM_PORT" \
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

# --- Fixtures: the printer, a PLA spool, the test file --------------------------------
if [[ "$PRINTER" == sim ]]; then
  pid="$(api POST /api/printers "{\"name\":\"Sim\",\"firmware\":\"moonraker\",\"primary_url\":\"$SIM\",\"api_key\":null,\"serial_number\":null,\"access_code\":null,\"tags\":[],\"sort_order\":null}" | jq -r '.id // empty')"
elif [[ "$PRINTER" == mk4-emu ]]; then
  # Through the add-printer path (probe = the Test button), login on stdin, not argv.
  jq -nc --arg h "$MK4" --arg u "$(val mk4-emu user)" --arg p "$(val mk4-emu password)" \
    '{name: "MK4-emu", firmware: "prusalink", host: $h, username: $u, access_code: $p}' |
    curl -s -m 60 -o "$RUN/body" -w '%{http_code}' -X POST -H "Authorization: Bearer $token" \
      -H 'Content-Type: application/json' --data @- "$BASE/api/setup/printers" >"$RUN/code"
  pid="$(jq -r '.printer.id // empty' "$RUN/body")"
  checks="$(jq -c '[.probe.checks[]? | "\(.label): \(.detail)"]' "$RUN/body" | redact)"
  [[ -n "$pid" ]] && pass add-prusalink "$checks" || fail add-prusalink "HTTP $(code): $(redact <"$RUN/body" | head -c 300)"
elif [[ "$PRINTER" == ender3-sim ]]; then
  # Through the add-printer path (probe = M115), with the Ender-3 preset, streamed.
  jq -nc --arg h "$ENDER" '{name: "Ender3-sim", firmware: "marlin_tcp", host: $h,
    marlin: {model: "ender3", bed_x: 220, bed_y: 220, bed_z: 250, nozzle_diameter: 0.4, print_mode: "stream"}}' |
    curl -s -m 60 -o "$RUN/body" -w '%{http_code}' -X POST -H "Authorization: Bearer $token" \
      -H 'Content-Type: application/json' --data @- "$BASE/api/setup/printers" >"$RUN/code"
  pid="$(jq -r '.printer.id // empty' "$RUN/body")"
  checks="$(jq -c '[.probe.checks[]? | "\(.label): \(.detail)"]' "$RUN/body")"
  [[ -n "$pid" ]] && pass add-marlin "$checks" || fail add-marlin "HTTP $(code): $(head -c 300 "$RUN/body")"
else
  # Through the add-printer path (probe + Test), with the key on stdin, not argv.
  printf '{"name":"OctoPrint-sim","firmware":"octoprint","host":"%s","api_key":"%s"}' "$OCTO" "$OCTO_KEY" |
    curl -s -m 60 -o "$RUN/body" -w '%{http_code}' -X POST -H "Authorization: Bearer $token" \
      -H 'Content-Type: application/json' --data @- "$BASE/api/setup/printers" >"$RUN/code"
  pid="$(jq -r '.printer.id // empty' "$RUN/body")"
  checks="$(jq -c '[.probe.checks[]? | "\(.label): \(.detail)"]' "$RUN/body" | redact)"
  [[ -n "$pid" ]] && pass add-octoprint "$checks" || fail add-octoprint "HTTP $(code): $(redact <"$RUN/body" | head -c 300)"
fi
api PUT "/api/printers/$pid" '{"auto_start_from_queue":true,"plate_clear":true}' >/dev/null

# --- Phone notifications: subscribe the stand-in phone, send a test -------------------
# pushed TITLE-REGEX: how many received messages have such a title.
pushed() { jq -s --arg re "$1" '[.[] | select(.ok and (.title | test($re)))] | length' "$RUN/push.jsonl" 2>/dev/null || echo 0; }
if [[ -n "$push_pid" ]]; then
  device="$(api POST /api/push/subscriptions "$(cat "$RUN/push-device.json")" | jq -r '.id // empty')"
  api POST "/api/push/subscriptions/${device:-0}/test" >/dev/null
  if [[ -n "$device" && "$(code)" == 204 && "$(pushed 'test notification')" == 1 ]]; then pass push-test "device $device got the test, signature ok"
  else fail push-test "device '$device', HTTP $(code): $(head -c 200 "$RUN/body"); $(cat "$RUN/push.jsonl" 2>/dev/null)"; fi
fi
sm() {  # sm PATH JSON: POST to this server's built-in Spoolman
  curl -s -m 10 -H 'Content-Type: application/json' --data "$2" "http://127.0.0.1:$SM_PORT$1" | tee -a "$RUN/api.log"
}
fil="$(sm /api/v1/filament '{"name":"E2E PLA","material":"PLA","density":1.24,"diameter":1.75,"weight":1000}' | jq -r '.id // empty')"
spool="$(sm /api/v1/spool "{\"filament_id\":${fil:-0},\"remaining_weight\":1000}" | jq -r '.id // empty')"
# Sim's file also carries the object labels of a plate of two swatches, under a name that
# says nothing about swatches: finishing it marks both filaments, cancelling it neither.
swatches=()
if [[ "$PRINTER" == sim ]]; then
  for c in A B; do
    swatches+=("$(sm /api/v1/filament "{\"name\":\"E2E swatch $c\",\"material\":\"PLA\",\"density\":1.24,\"diameter\":1.75}" | jq -r '.id // empty')")
  done
  { cat "$GCODE"; printf '; printing object swatch-fil%s-e2e.stl id:0 copy 0\n' "${swatches[@]}"; } >"$RUN/$GNAME.gcode"
  GCODE="$RUN/$GNAME.gcode"
fi
# swatch_flags: the two filaments' swatch extra field, e.g. "true true".
swatch_flags() {
  local i
  for i in "${swatches[@]}"; do
    curl -s -m 5 "http://127.0.0.1:$SM_PORT/api/v1/filament/$i" | jq -r '.extra.swatch // "unset"'
  done | paste -sd' '
}
file_id="$(curl -s -m 30 -H "Authorization: Bearer $token" -F "file=@$GCODE" "$BASE/api/library/upload?path=" | jq -r '.entries[0].id // empty')"
if [[ -n "$pid" && -n "$spool" && -n "$file_id" ]]; then pass fixtures "printer $pid, spool $spool, file $file_id"
else fail fixtures "printer '$pid' spool '$spool' file '$file_id'"; exit 1; fi

if [[ -n "$CONNECT_INI" ]]; then
  # Pair with the token the printer already has (stdin, never argv or the log).
  ini_val token | jq -Rc '{token: .}' |
    curl -s -m 10 -o "$RUN/body" -w '%{http_code}' -X POST -H "Authorization: Bearer $token" \
      -H 'Content-Type: application/json' --data @- "$BASE/api/printers/$pid/connect" >"$RUN/code"
  [[ "$(code)" == 2* ]] && pass connect-pair "printer's own token kept" || { fail connect-pair "HTTP $(code): $(head -c 200 "$RUN/body")"; exit 1; }
  link() { api GET "/api/printers/$pid/connect" | jq -c '.link'; }
  linked() { [[ "$(link | jq -r '.live')" == true ]]; }
  if wait_for $((60 * SLOW)) linked; then pass connect-linked "$(link)"
  else fail connect-linked "$(link); is Connect Enabled on the printer, pointed at $(ini_val hostname):$PORT?"; exit 1; fi
fi
online() { [[ "$(status | jq -r '.state')" == idle ]]; }
wait_for 60 online && pass printer-online "idle" || { fail printer-online "$(status | jq -c '{state}')"; exit 1; }
watch_waiting=1

if [[ "$PRINTER" == sim ]]; then
  # The spool steps need a [spoolman] section in Sim's moonraker.conf (Foreman sets the
  # active spool there). A spool left active by an earlier run is unloaded first.
  active="$(curl -s -m 5 "$SIM/server/spoolman/spool_id" | jq -r 'if .result then (.result.spool_id // "none") else "no-section" end')"
  case "$active" in
    no-section) fail sim-spoolman "Sim's moonraker.conf has no [spoolman] section"; exit 1 ;;
    none) pass sim-spoolman "no active spool" ;;
    *) api POST "/api/printers/$pid/spools/unload" '{"tool":0}' >/dev/null
       pass sim-spoolman "unloaded leftover active spool $active (HTTP $(code))" ;;
  esac
elif [[ "$PRINTER" == mk4-emu ]]; then
  # PrusaLink knows nothing about spools: assigned in Foreman, Foreman deducts.
  fil_caps() { api GET /api/printers | jq -c --argjson p "$pid" '.[] | select(.id == $p) | .filament'; }
  if jq -e '.identity == "assigned" and .usage == "foreman_progress"' <<<"$(fil_caps)" >/dev/null; then
    pass filament-caps "$(fil_caps)"
  else fail filament-caps "$(fil_caps), want assigned / foreman_progress"; fi
  feats="$(api GET /api/printers | jq -c --argjson p "$pid" '.[] | select(.id == $p) | .capabilities')"
  if [[ -n "$CONNECT_INI" ]]; then
    # Linked over Connect: Mainsail-style control.
    want='.send and .print_control and .console and .jog and .set_temps and .motors_off and .extruder'
  else
    want='.send and .print_control and (.console | not) and (.jog | not) and (.set_temps | not) and (.webcam | not)'
  fi
  if jq -e "$want" <<<"$feats" >/dev/null; then
    pass capabilities "$feats"
  else fail capabilities "$feats"; fi
  if [[ -n "$CONNECT_INI" ]]; then
    # Console and a heater target over Connect, read back from the printer's telemetry.
    api POST "/api/printers/$pid/commands/gcode" '{"command":"M117 Foreman e2e"}' >/dev/null
    [[ "$(code)" == 204 ]] && pass connect-console "M117 finished on the printer" || fail connect-console "HTTP $(code): $(head -c 200 "$RUN/body")"
    api POST "/api/printers/$pid/commands/set_bed_temp" '{"target":35}' >/dev/null
    bed_target() { [[ "$(status | jq -r '.bed.target // 0 | floor')" == 35 ]]; }
    if [[ "$(code)" == 204 ]] && wait_for $((10 * SLOW)) bed_target; then pass connect-set-temp "bed target 35 in the printer's telemetry"
    else fail connect-set-temp "HTTP $(code), status bed $(status | jq -c '.bed')"; fi
    api POST "/api/printers/$pid/commands/set_bed_temp" '{"target":0}' >/dev/null
    bed_off() { [[ "$(status | jq -r '.bed.target // 0 | floor')" == 0 ]]; }
    wait_for $((10 * SLOW)) bed_off || fail connect-set-temp "bed target not back to 0: $(status | jq -c '.bed')"
  fi
elif [[ "$PRINTER" == ender3-sim ]]; then
  # Marlin knows nothing about spools: assigned in Foreman, Foreman counts what it streams.
  fil_caps() { api GET /api/printers | jq -c --argjson p "$pid" '.[] | select(.id == $p) | .filament'; }
  if jq -e '.identity == "assigned" and .usage == "foreman_stream"' <<<"$(fil_caps)" >/dev/null; then
    pass filament-caps "$(fil_caps)"
  else fail filament-caps "$(fil_caps), want assigned / foreman_stream"; fi
  feats="$(api GET /api/printers | jq -c --argjson p "$pid" '.[] | select(.id == $p) | .capabilities')"
  if jq -e '.send and .print_control and .console and .jog and .set_temps and (.webcam | not) and (.files | not)' <<<"$feats" >/dev/null; then
    pass capabilities "$feats"
  else fail capabilities "$feats"; fi
else
  # What Foreman made of the plugin: filament caps and Attention.
  want_usage=$( ((PLUGIN)) && echo host_live || echo foreman_progress)
  fil_caps() { api GET /api/printers | jq -c --argjson p "$pid" '.[] | select(.id == $p) | .filament'; }
  caps_right() { [[ "$(fil_caps | jq -r '.usage')" == "$want_usage" ]]; }
  if wait_for 30 caps_right; then pass filament-caps "$(fil_caps)"
  else fail filament-caps "$(fil_caps), want usage $want_usage"; fi
  kinds() { api GET /api/attention | jq -c --argjson p "$pid" '[.[] | select(.printer_id == $p) | .kind]'; }
  if (( PLUGIN )); then
    att="$(kinds)"
    jq -e 'index("spoolman_elsewhere") == null and index("spoolman_plugin_hint") == null' <<<"$att" >/dev/null \
      && pass plugin-attention "none ($att)" || fail plugin-attention "$att"
  else
    hint() { kinds | jq -e 'index("spoolman_plugin_hint") != null' >/dev/null; }
    wait_for 30 hint && pass plugin-hint "$(kinds)" || fail plugin-hint "$(kinds)"
  fi
fi

# --- Send dialog: file step, printer step, inline spool load --------------------------
files="$(api GET "/api/send/files?q=$GNAME&limit=12")"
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
if [[ "$(code)" == 2* ]] && jq -e '.ok' <<<"$r" >/dev/null; then
  pass send-print-now "$(jq -r '.message' <<<"$r")"
  # Our job too: cleanup cancels it if a later step fails while it is on the printer.
  ours_active=1; our_file="$(jq -r '.file' <<<"$r")"
else fail send-print-now "HTTP $(code): $(head -c 300 <<<"$r")"; exit 1; fi

r="$(api POST /api/send "{\"file_id\":$file_id,\"printer_id\":$pid,\"mode\":\"queue\",\"accept_manual_swaps\":false}")"
our_item="$(jq -r '.queue.item_id // empty' <<<"$r")"
[[ -n "$our_item" ]] && pass send-queue "item $our_item" || fail send-queue "HTTP $(code): $(head -c 300 <<<"$r")"

# --- Job 1: printing, progress, finished ---------------------------------------------
printing() { [[ "$(status | jq -r '.state')" == printing ]]; }
if wait_start printing; then
  first_file="$(status | jq -r '.filename')"
  # Marlin: the printer has no job name of its own; the run knows it from Foreman.
  [[ "$PRINTER" == ender3-sim ]] && our_file="$first_file"
  streamed="$(status | jq -r '.streamed_by_foreman // false')"
  [[ "$PRINTER" != ender3-sim || "$streamed" == true ]] && : || fail streamed-notice "streamed_by_foreman $streamed"
  pass printing "$first_file; printer: $(host_state)"
else fail printing "$stuck"; exit 1; fi

p1="$(status | jq -r '.progress // 0')"
moved() { local p; p="$(status | jq -r '.progress // 0')"; awk -v a="$p1" -v b="$p" 'BEGIN{exit !(b > a)}'; }
if wait_for $((120 * SLOW)) moved; then pass progress-moves "$p1 -> $(status | jq -r '.progress')"
else fail progress-moves "${stuck:-stuck at $p1}"; [[ -n "$stuck" ]] && exit 1; fi

# Ended: complete passes; an error or cancel ends the wait at once.
ended() { [[ "$(status | jq -r '"\(.state) \(.print_end)"')" =~ ^idle\ (complete|error|cancelled)$ ]]; }
if wait_for $((600 * SLOW)) ended && [[ "$(status | jq -r '.print_end')" == complete ]]; then pass finished "printer: $(host_state)"
else fail finished "${stuck:-$(status | jq -c '{state, print_end, progress, print_message}')}"; exit 1; fi

sleep 5
if [[ -n "$push_pid" ]]; then
  [[ "$(pushed '^Sim: print finished')" == 1 ]] \
    && pass push-print-done "$(jq -r 'select(.ok) | .title' "$RUN/push.jsonl" | tail -n 1)" \
    || fail push-print-done "want one print-done push: $(cat "$RUN/push.jsonl" 2>/dev/null)"
fi
plate="$(api GET /api/printers | jq -r --argjson p "$pid" '.[] | select(.id == $p) | .plate_clear')"
q2="$(queue_item "$our_item" | jq -r '.status')"
if [[ "$plate" == false && "$q2" == waiting ]]; then pass plate-gate-holds "plate_clear false, item $our_item waiting"
else fail plate-gate-holds "plate_clear $plate, item $our_item $q2"; fi

if [[ "$PRINTER" == sim ]]; then
  flags="$(swatch_flags)"
  [[ "$flags" == "true true" ]] && pass swatch-plate-marked "filaments ${swatches[*]}: $flags" \
    || fail swatch-plate-marked "filaments ${swatches[*]}: $flags, want true true"
  # Unmarked by hand, so the cancelled job below has something it must leave alone.
  for i in "${swatches[@]}"; do api PUT "/api/filaments/$i/swatch" '{"printed":false}' >/dev/null; done
fi

# --- Plate cleared -> next queued job starts -----------------------------------------
api POST "/api/printers/$pid/plate-cleared" >/dev/null
[[ "$(code)" == 2* ]] && pass plate-cleared "HTTP $(code)" || fail plate-cleared "HTTP $(code): $(cat "$RUN/body")"

next_started() { [[ "$(queue_item "$our_item" | jq -r '.status')" == printing ]] && printing; }
if wait_start next_started; then
  ours_active=1
  our_file="$(status | jq -r '.filename')"
  pass next-job-starts "item $our_item printing $our_file"
else
  # Our queued job may be on the printer, stuck: cleanup cancels it (ours only).
  [[ "$(queue_item "$our_item" | jq -r '.status')" == printing ]] && { ours_active=1; our_file="$(status | jq -r '.filename')"; }
  fail next-job-starts "$stuck; item: $(queue_item "$our_item" | jq -c '{status, error}')"; exit 1
fi

# --- Cancel it: only our own job --------------------------------------------------------
sleep 5
if ! ours_printing || [[ "$(queue_item "$our_item" | jq -r '.status')" != printing ]]; then
  fail cancel "$PRINTER is not printing our job ($(host_state)); not touching it"; exit 1
fi
# Pause our own job: Sim's filament sensor sees no filament, so this is a runout.
if [[ -n "$push_pid" ]]; then
  sensor="$(curl -s -m 5 -G "$SIM/printer/objects/query" --data-urlencode 'filament_motion_sensor runout_sensor' |
    jq -r '.result.status["filament_motion_sensor runout_sensor"] | "\(.enabled) \(.filament_detected)"')"
  if [[ "$sensor" != "true false" ]]; then
    skip push-runout "Sim's runout_sensor is '$sensor' (enabled detected), want 'true false'"
  else
    api POST "/api/printers/$pid/commands/pause" '{}' >/dev/null
    runout_pushed() { [[ "$(pushed '^Sim: filament runout')" == 1 ]]; }
    if wait_for 30 runout_pushed; then pass push-runout "paused -> pushed 'Sim: filament runout'"
    else fail push-runout "HTTP $(code), status $(status | jq -c '{state, filament_runout}'); $(cat "$RUN/push.jsonl")"; fi
    api POST "/api/printers/$pid/commands/resume" '{}' >/dev/null
    runout_cleared() { printing && [[ "$(api GET /api/attention | jq '[.[] | select(.kind == "runout")] | length')" == 0 ]]; }
    wait_for 30 runout_cleared && pass runout-cleared "resumed, attention item gone" \
      || fail runout-cleared "$(status | jq -c '{state, filament_runout}')"
  fi
fi
t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
# A cancelled item leaves the queue board; its job in history says how it ended.
our_job() { api GET "/api/jobs?printer_id=$pid&outcome=all&limit=20" | jq -c --argjson i "$our_item" '[.jobs[] | select(.queue_item_id == $i)][0] | {id, end}'; }
cancelled() { [[ "$(status | jq -r '.print_end')" == cancelled && "$(our_job | jq -r '.end')" == cancelled ]]; }
if wait_for $((90 * SLOW)) cancelled; then
  ours_active=0
  pass cancel "job $(our_job); printer: $(host_state)"
else fail cancel "${stuck:-printer: $(status | jq -c '{state, print_end}')}, job: $(our_job)"; fi

jobs="$(api GET "/api/jobs?printer_id=$pid&outcome=all&limit=20" | jq -c '[.jobs[] | .end] | sort')"
[[ "$jobs" == '["cancelled","complete"]' ]] && pass job-history "$jobs" || fail job-history "$jobs"

if [[ "$PRINTER" == sim ]]; then
  flags="$(swatch_flags)"
  [[ "$flags" == "false false" ]] && pass swatch-cancel-unmarked "$flags" \
    || fail swatch-cancel-unmarked "$flags, want false false"
  # Our cancelled job rated as a failure (the paused runout): history and stats take it.
  api PATCH "/api/jobs/$(our_job | jq -r '.id')" '{"outcome":"failed","fail_category":"filament"}' >/dev/null
  [[ "$(code)" == 2* ]] && jq -e '.outcome == "failed" and .fail_category == "filament"' "$RUN/body" >/dev/null \
    && pass fail-rated "failed · filament" || fail fail-rated "HTTP $(code): $(head -c 200 "$RUN/body")"
  stats="$(api GET "/api/jobs/stats?printer_id=$pid" | jq -c '{failed, fail_reasons, fail_days, fails_by_material}')"
  jq -e '.failed == 1 and .fail_reasons[0].category == "filament" and .fail_reasons[0].count == 1
      and ([.fail_days[].jobs] | add) == 2 and .fails_by_material[0].failed == 1' <<<"$stats" >/dev/null \
    && pass fail-stats "$stats" || fail fail-stats "$stats"
fi

# --- A slicer's "Upload and print" on the one URL: the printer's key picks Sim --------
if [[ "$PRINTER" == sim ]]; then
  api PUT /api/settings/library '{"allow_slicer_print":true}' >/dev/null
  api POST "/api/printers/$pid/plate-cleared" >/dev/null
  # The key goes to curl through a pipe, not argv, and never into api.log.
  skey="$(curl -s -m 10 -X POST -H "Authorization: Bearer $token" "$BASE/api/slicers/$pid/key" | jq -r '.secret // empty')"
  slicer() { curl -s -m 30 -o "$RUN/body" -w '%{http_code}' -K <(printf 'header = "X-Api-Key: %s"\n' "$skey") "$@"; }
  v="$(slicer "$BASE/api/version")"; p="$(slicer "$BASE/api/printers")"
  if [[ -n "$skey" && "$v" == 200 && "$p" == 403 ]]; then pass slicer-key "Test button 200, rest of the API 403"
  else fail slicer-key "version $v, printers $p"; fi
  up="$(slicer -F "file=@$GCODE" -F print=true "$BASE/api/files/local")"
  our_item="$(api GET /api/queue | jq -r --argjson p "$pid" '[.lanes[].items[].item | select(.source == "slicer" and .printer_id == $p) | .id][0] // empty')"
  if [[ "$up" == 201 && -n "$our_item" ]]; then pass slicer-queues "upload $up, item $our_item for printer $pid"
  else fail slicer-queues "upload $up, item '$our_item': $(head -c 200 "$RUN/body")"; exit 1; fi
  if wait_start next_started; then
    ours_active=1; our_file="$(status | jq -r '.filename')"
    pass slicer-print-starts "$our_file"
  else
    [[ "$(queue_item "$our_item" | jq -r '.status')" == printing ]] && { ours_active=1; our_file="$(status | jq -r '.filename')"; }
    fail slicer-print-starts "$stuck; item: $(queue_item "$our_item" | jq -c '{status, error}')"; exit 1
  fi
  sleep 5
  if ! ours_printing; then fail slicer-cancel "not printing our job ($(host_state)); not touching it"; exit 1; fi
  t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
  api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
  if wait_for $((90 * SLOW)) cancelled; then ours_active=0; pass slicer-cancel "printer: $(host_state)"
  else fail slicer-cancel "${stuck:-printer: $(status | jq -c '{state, print_end}')}"; fi
fi

if [[ -n "$CONNECT_INI" ]]; then
  if (( dialogs_answered )); then
    pass connect-dialogs "$dialogs_answered answered through Foreman: $(cut -c1-300 "$RUN/dialogs.log" | tr '\n' ' ')"
  else skip connect-dialogs "no dialog came up on the printer's screen"; fi
fi

# --- Filament: exactly one reporter per job (OctoPrint, PrusaLink, Marlin) --------------
if [[ "$PRINTER" == octoprint-sim || "$PRINTER" == mk4-emu || "$PRINTER" == ender3-sim ]]; then
  job_facts() {
    api GET "/api/jobs?printer_id=$pid&outcome=all&limit=20" | jq -c '[.jobs[] | {id, end, usage_reporter, usage_source,
      outcome_confirmed, progress_confirmed, grams_used, grams_deducted, mm: [.tools[].mm_estimate]}]'
  }
  jf="$(job_facts)"
  # Evidence on every job: per-tool estimate, last progress, whether the end is confirmed.
  if jq -e 'all(.[]; (.mm | any(. != null)) and .progress_confirmed != null
      and ((.end == "complete" and .outcome_confirmed == "finished") or (.end == "cancelled" and .outcome_confirmed == "failed")))' \
      <<<"$jf" >/dev/null; then
    pass job-evidence "$(jq -c '[.[] | {end, outcome_confirmed, progress_confirmed, mm}]' <<<"$jf")"
  else fail job-evidence "$jf"; fi
  used_g() { curl -s -m 5 "http://127.0.0.1:$SM_PORT/api/v1/spool/$spool" | jq -r '.used_weight // 0'; }
  deducted="$(jq -r '[.[].grams_deducted] | add' <<<"$jf")"
  if (( PLUGIN )); then
    # OctoPrint-Spoolman reports to this run's Spoolman; Foreman deducts nothing.
    if jq -e 'all(.[]; .usage_reporter == "octoprint" and .usage_source == "host_live" and .grams_deducted == 0)' <<<"$jf" >/dev/null; then
      pass foreman-no-deduct "$(jq -c '[.[] | {end, usage_reporter, grams_deducted}]' <<<"$jf")"
    else fail foreman-no-deduct "$jf"; fi
    measured() { awk -v g="$(used_g)" 'BEGIN{exit !(g > 0)}'; }
    if wait_for 60 measured; then
      pass spool-down-by-octoprint "spool $spool used $(used_g) g as OctoPrint measured (Foreman's own estimate: $(jq -r '[.[].grams_used // 0] | add' <<<"$jf") g)"
    else fail spool-down-by-octoprint "spool $spool used $(used_g) g"; fi
  else
    # No plugin: Foreman deducts the file's estimate × progress, once per job; on
    # Marlin what it counted while streaming (foreman_stream).
    want_src=$([[ "$PRINTER" == ender3-sim ]] && echo foreman_stream || echo foreman_progress)
    if jq -e --arg s "$want_src" 'all(.[]; .usage_reporter == "foreman" and .usage_source == $s)' <<<"$jf" >/dev/null \
        && awk -v d="$deducted" 'BEGIN{exit !(d > 0)}'; then
      pass foreman-deducts "$(jq -c '[.[] | {end, grams_used, grams_deducted}]' <<<"$jf")"
    else fail foreman-deducts "$jf"; fi
    if awk -v u="$(used_g)" -v d="$deducted" 'BEGIN{x=u-d; exit !(x < 0.05 && x > -0.05)}'; then
      pass spool-down-by-foreman "spool $spool used $(used_g) g = deducted $deducted g"
    else fail spool-down-by-foreman "spool used $(used_g) g, Foreman deducted $deducted g"; fi
    if [[ "$PRINTER" == ender3-sim ]]; then
      # The finished job: 78.0 mm counted (80 mm extruded, 2 mm retracted at the end)
      # = 0.23 g of 1.75 mm PLA; the file's estimate (80 mm) would be 0.24 g.
      done_g="$(jq -r '[.[] | select(.end == "complete") | .grams_deducted][0] // 0' <<<"$jf")"
      if awk -v g="$done_g" 'BEGIN{exit !(g >= 0.225 && g <= 0.235)}'; then
        pass exact-count "finished job deducted $done_g g (78.0 mm counted)"
      else fail exact-count "finished job deducted $done_g g, want 0.23 (78.0 mm)"; fi
    fi
  fi
fi
