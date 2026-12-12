#!/usr/bin/env bash
# Filament engine against a real Moonraker (Sim, the Klipper simulator): is the filament
# of one print deducted exactly once? One print per mode, about 3 minutes each.
#   bash scripts/e2e-usage-sim.sh link-up     Moonraker's [spoolman] pointed at this run's
#                                             Foreman and connected: Moonraker reports,
#                                             Foreman deducts nothing
#   bash scripts/e2e-usage-sim.sh link-late   same, but the link is down when the print
#                                             starts and comes up halfway: Moonraker sends
#                                             its backlog, so Foreman must not deduct too
#   bash scripts/e2e-usage-sim.sh forced      link up, but the printer is set to "Foreman
#                                             (from the file)": only Foreman deducts, and
#                                             Moonraker has its spool back afterwards
#   bash scripts/e2e-usage-sim.sh live       link as it is on Sim (not connected): Foreman
#                                             deducts in live steps; its server is killed
#                                             (kill -9) mid-print and started again
#   bash scripts/e2e-usage-sim.sh enough      no print: Send warns when the spool might not
#                                             hold enough, and blocks when it can't
# The link modes change `server:` under [spoolman] in Sim's moonraker.conf and restart
# Moonraker, only while Sim is idle, and put it back at the end. Foreman's Spoolman
# listens on loopback only; socat opens it on the LAN address, which is how the link is
# brought up at a chosen moment. Needs port 7912 free (stop the dev server first).
# Scratch data dir and port 9191; always stops its own server and socat.
set -u
ROOT="$(git rev-parse --show-toplevel)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$HERE/lib-nice.sh"
MODE="${1:-}"
case "$MODE" in link-up | link-late | forced | live | enough) ;; *) echo "usage: $0 link-up|link-late|forced|live|enough" >&2; exit 2 ;; esac
LINKED=0; [[ "$MODE" == link-* || "$MODE" == forced ]] && LINKED=1   # changes Sim's [spoolman] server
PORT="${E2E_PORT:-9191}"
SM_PORT=7912
BASE="http://127.0.0.1:$PORT"
SM="http://127.0.0.1:$SM_PORT"
TOML="$ROOT/test-printers.local.toml"
sim_host="$(awk '/^\[/{s=($0=="[sim]");next} s&&$1=="host"{sub(/^[^=]*=[ \t]*/,"");gsub(/"/,"");print;exit}' "$TOML" 2>/dev/null)"
sim_host="${sim_host:-10.0.0.11}"
SIM="http://$sim_host:7125"
RUN="$ROOT/.dev-logs/scratch/e2e-usage-$MODE-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data" "$RUN/spoolman"

fails=0; server_pid=""; socat_pid=""; token=""; pid=""; our_file=""; old_url=""; loaded=0
pass() { printf 'PASS  %-18s %s\n' "$1" "${2:-}"; }
fail() { printf 'FAIL  %-18s %s\n' "$1" "${2:-}"; fails=$((fails + 1)); }
die() { fail "$@"; exit 1; }
wait_for() { local limit=$1; shift; local t0=$SECONDS; until "$@"; do (( SECONDS - t0 > limit )) && return 1; sleep 1; done; }

sim_stats() { curl -s -m 5 "$SIM/printer/objects/query?print_stats" | jq -r '.result.status.print_stats | "\(.state) \(.filename)"'; }
sim_idle() { [[ "$(sim_stats)" =~ ^(standby|complete|cancelled|error)\  ]]; }
sim_ready() { curl -s -m 2 "$SIM/server/info" | jq -e '.result.klippy_state == "ready"' >/dev/null 2>&1; }
link() { curl -s -m 5 "$SIM/server/spoolman/status" | jq -c '.result'; }
link_is() { [[ "$(link | jq -r '.spoolman_connected')" == "$1" ]]; }
conf_url() { curl -s -m 5 "$SIM/server/config" | jq -r '.result.config.spoolman.server // empty'; }
conf_is() { sim_ready && [[ "$(conf_url)" == "$1" ]]; }
set_conf() {  # set_conf URL: only [spoolman] server:, then restart Moonraker
  "$HERE/sim-ssh.sh" "sed -i '/^\[spoolman\]/,/^\[/ s#^server:.*#server: $1#' ~/printer_data/config/moonraker.conf" || return 1
  curl -s -m 10 -X POST "$SIM/server/restart" >/dev/null
  sleep 3
  wait_for 90 conf_is "$1"
}

api() { curl -s -m 60 -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }
sm() { curl -s -m 10 -X "$1" -H 'Content-Type: application/json' ${3:+--data "$3"} "$SM$2"; }
status() { api GET "/api/printers/$pid/status"; }

start_server() {
  FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
    FOREMAN_CONFIG_FILE="$RUN/config.toml" SPOOLMAN_DIR_DATA="$RUN/spoolman" \
    SPOOLMAN_HOST=127.0.0.1 SPOOLMAN_PORT="$SM_PORT" \
    setsid "$BIN" >>"$RUN/server.log" 2>&1 </dev/null &
  server_pid=$!
  wait_for 60 curl -sf -m 1 -o "$RUN/health" "$BASE/api/health" && grep -q "$(git -C "$ROOT" rev-parse --short HEAD)" "$RUN/health"
}
open_lan() {  # Foreman's Spoolman on the LAN address, through socat
  socat "TCP-LISTEN:$SM_PORT,bind=$LAN,reuseaddr,fork" "TCP:127.0.0.1:$SM_PORT" 2>"$RUN/socat.log" &
  socat_pid=$!
}

finish() {
  # Only our own print is ever cancelled.
  if [[ -n "$our_file" && "$(sim_stats)" =~ ^(printing|paused)\  && "$(sim_stats)" == *" ${our_file##*/gcodes/}" ]]; then
    echo "cleanup: cancelling our own print"
    t="$(api POST "/api/printers/$pid/confirm-cancel" | jq -r '.confirm_token // empty')"
    api POST "/api/printers/$pid/commands/cancel" "{\"confirm_token\":\"$t\"}" >/dev/null
    wait_for 60 sim_idle
  fi
  (( loaded )) && api POST "/api/printers/$pid/spools/unload" '{"tool":0}' >/dev/null
  if [[ -n "$old_url" ]]; then
    if wait_for 60 sim_idle && set_conf "$old_url"; then pass sim-restored "[spoolman] server: $(conf_url)"
    else fail sim-restored "set it back by hand: server: $old_url"; fi
  fi
  [[ -n "$socat_pid" ]] && kill "$socat_pid" 2>/dev/null
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null
    for _ in $(seq 1 20); do kill -0 "$server_pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$server_pid" 2>/dev/null && kill -9 "$server_pid" 2>/dev/null
  fi
  echo "logs: $RUN"
  if (( fails )); then echo "RESULT: $fails step(s) FAILED"; exit 1; fi
  echo "RESULT: all steps passed"
}
trap finish EXIT
trap 'exit 130' INT TERM

# --- Ports, Sim, build ------------------------------------------------------------------
ss -ltn | grep -qE ":($PORT|$SM_PORT)\b" && die ports "$PORT or $SM_PORT in use"
LAN="$(ip -4 route get "$sim_host" | awk '{for(i=1;i<NF;i++) if($i=="src"){print $(i+1); exit}}')"
[[ -n "$LAN" ]] || die lan-address "no route to $sim_host"
sim_idle && pass sim-idle "$(sim_stats)" || die sim-idle "busy, not touching it: $(sim_stats)"
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$ROOT/Cargo.toml" 2>&1 | grep -E "^error" && die build

if (( LINKED )); then
  was="$(conf_url)"
  [[ -n "$was" ]] || die sim-config "no [spoolman] on Sim (scripts/sim-enable-spoolman.sh)"
  old_url="$was"
  set_conf "http://$LAN:$SM_PORT" && pass sim-config "[spoolman] $was -> $(conf_url)" || die sim-config "now $(conf_url)"
fi

# --- Server, admin, fixtures --------------------------------------------------------------
start_server && pass server-up || die server-up "$(cat "$RUN/health" 2>/dev/null)"
code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | grep -oE 'Setup code: [A-Z0-9]{4}-[A-Z0-9]{4}' | head -1 | cut -d' ' -f3)"
token="$(curl -s -m 10 -H 'Content-Type: application/json' \
  --data "{\"code\":\"$code\",\"username\":\"e2e\",\"password\":\"e2e-usage-$RANDOM-$RANDOM\",\"return_token\":true}" \
  "$BASE/api/auth/setup" | jq -r '.token // empty')"
[[ -n "$token" ]] || die admin-setup
fil="$(sm POST /api/v1/filament '{"name":"E2E PLA","material":"PLA","density":1.24,"diameter":1.75,"weight":1000}' | jq -r '.id // empty')"
spool="$(sm POST /api/v1/spool "{\"filament_id\":${fil:-0},\"remaining_weight\":1000}" | jq -r '.id // empty')"
[[ "$MODE" == link-up || "$MODE" == forced ]] && open_lan

GCODE="$RUN/Foreman_usage_$MODE.gcode"
if (( ! LINKED )); then
  # The same short print, its header claiming 4000 mm (about 11.9 g): enough for live
  # steps of 1 g without extruding that much.
  sed 's/^; filament used \[mm\] = .*/; filament used [mm] = 4000.0/' "$HERE/sim/Foreman_sim_short_square.gcode" >"$GCODE"
else cp "$HERE/sim/Foreman_sim_short_square.gcode" "$GCODE"; fi
pid="$(api POST /api/printers "{\"name\":\"Sim\",\"firmware\":\"moonraker\",\"primary_url\":\"$SIM\",\"api_key\":null,\"serial_number\":null,\"access_code\":null,\"tags\":[],\"sort_order\":null}" | jq -r '.id // empty')"
file_id="$(curl -s -m 30 -H "Authorization: Bearer $token" -F "file=@$GCODE" "$BASE/api/library/upload?path=" | jq -r '.entries[0].id // empty')"
[[ -n "$pid" && -n "$spool" && -n "$file_id" ]] && pass fixtures "printer $pid, spool $spool, file $file_id" || die fixtures "'$pid' '$spool' '$file_id'"
[[ "$MODE" == forced ]] && api PUT "/api/printers/$pid" '{"usage_reporter":"foreman"}' >/dev/null
online() { [[ "$(status | jq -r '.state')" == idle ]]; }
wait_for 60 online || die printer-online "$(status | jq -c '{state}')"

want_link=$([[ "$MODE" == link-up || "$MODE" == forced ]] && echo true || echo false)
wait_for 30 link_is "$want_link" && pass link-at-start "$(link)" || die link-at-start "want connected=$want_link: $(link)"
sleep 2   # let Foreman hear about the link too

r="$(api POST "/api/printers/$pid/spools/load" "{\"tool\":0,\"spool_id\":$spool,\"override_reason\":null}")"
spool_active() { [[ "$(link | jq -r '.spool_id')" == "$spool" ]]; }
wait_for 15 spool_active && { loaded=1; pass spool-load "$(link)"; } || die spool-load "$(head -c 300 <<<"$r")"

# --- Enough filament? (no print) --------------------------------------------------------------
if [[ "$MODE" == enough ]]; then
  row() { api GET "/api/send/check/$file_id" | jq -c --argjson p "$pid" '.[] | select(.printer_id == $p)'; }
  set_range() { sm PATCH "/api/v1/spool/$spool" "{\"extra\":{\"remaining_min\":\"$1\",\"remaining_max\":\"$2\"}}" >/dev/null; sleep 1; }
  sm PATCH "/api/v1/spool/$spool" '{"remaining_weight":12}' >/dev/null; sleep 2
  # The file needs 11.93 g; the spool holds about 12 g, somewhere from 5 to 20.
  set_range 5 20
  r="$(row)"; echo "$r" >"$RUN/check-maybe.json"
  grep -qi 'might not be enough' <<<"$r" && pass warns "$(jq -c '{verdict, group, reason}' <<<"$r")" || fail warns "$(head -c 600 <<<"$r")"
  jq -e '.actions.print_now' <<<"$r" >/dev/null && pass overridable "Print now still offered" || fail overridable "$(jq -c '{verdict, actions}' <<<"$r")"
  BASE="$BASE" TOKEN="$token" FILE="$(basename "$GCODE" .gcode)" OUT="$RUN/send-might-not-be-enough.png" \
    "${NICE[@]}" node "$HERE/send-enough-shot.cjs" 2>&1 | tee "$RUN/shot.log"
  grep -q "^PASS" "$RUN/shot.log" && ! grep -q "^FAIL" "$RUN/shot.log" || fails=$((fails + 1))
  # At most 8 g left: not enough, whatever the truth is.
  sm PATCH "/api/v1/spool/$spool" '{"remaining_weight":7}' >/dev/null; sleep 2
  set_range 5 8
  r="$(row)"; echo "$r" >"$RUN/check-no.json"
  jq -e '.verdict == "not_enough" and (.actions.print_now | not) and .actions.queue' <<<"$r" >/dev/null \
    && pass blocks "$(jq -c '{verdict, group, reason}' <<<"$r")" || fail blocks "$(head -c 600 <<<"$r")"
  exit 0
fi

# --- One print ------------------------------------------------------------------------------
r="$(api POST /api/send "{\"file_id\":$file_id,\"printer_id\":$pid,\"mode\":\"print_now\",\"plate_confirm\":true,\"accept_manual_swaps\":false}")"
jq -e '.ok' <<<"$r" >/dev/null 2>&1 && our_file="$(jq -r '.file' <<<"$r")" || die send "$(head -c 300 <<<"$r")"
printing() { [[ "$(status | jq -r '.state')" == printing ]]; }
wait_for 60 printing && pass printing "$(sim_stats)" || die printing "$(sim_stats)"
job() { api GET "/api/jobs?printer_id=$pid&outcome=all&limit=5" | jq -c '.jobs[0] | {id, end, usage_source, grams_used, grams_deducted}'; }
pass job-started "$(job)"

progress_over() { awk -v p="$(status | jq -r '.progress // 0')" -v w="$1" 'BEGIN{exit !(p > w)}'; }
used() { sm GET "/api/v1/spool/$spool" | jq -r '.used_weight // 0'; }
ledger() { api GET "/api/spools/$spool/usage" | jq -c '[.[] | {kind, best: .grams.best, min: .grams.min, max: .grams.max}]'; }
if [[ "$MODE" == link-late ]]; then
  wait_for 120 progress_over 0.5 || die half-way "$(status | jq -c '{state, progress}')"
  echo "before the link comes up: $(link)"
  open_lan
  wait_for 40 link_is true && pass link-comes-up "$(link)" || die link-comes-up "$(link)"
elif [[ "$MODE" == live ]]; then
  stepped() { awk -v u="$(used)" 'BEGIN{exit !(u >= 3)}'; }
  wait_for 120 stepped && pass live-steps "spool used $(used) g mid-print: $(ledger)" || die live-steps "used $(used) g: $(ledger)"
  kill -9 "$server_pid"; wait "$server_pid" 2>/dev/null
  start_server && pass killed-restarted "kill -9 mid-print, server back; used $(used) g" || die killed-restarted
fi

finished() { [[ "$(sim_stats)" == complete\ * && "$(job | jq -r '.end')" == complete ]]; }
wait_for 300 finished && pass finished "$(job)" || die finished "$(sim_stats) / $(job)"
# Moonraker reports every 5 s: let it send everything it holds.
drained() { [[ "$(link | jq -c '.pending_reports')" == "[]" ]]; }
[[ "$MODE" == live ]] || { wait_for 30 drained || fail drained "$(link)"; }
sleep 8

# --- Exactly once ---------------------------------------------------------------------------
# 96 mm of 1.75 mm PLA = 0.286 g; the live file claims 4000 mm = 11.93 g.
src="$(job | jq -r '.usage_source')"
want_src=$([[ "$MODE" == live || "$MODE" == forced ]] && echo foreman_progress || echo host_live)
if [[ "$MODE" == forced ]]; then
  spool_active && pass spool-given-back "$(link)" || fail spool-given-back "$(link)"
fi
[[ "$src" == "$want_src" ]] && pass reporter "$src" || fail reporter "$src, want $want_src"
read -r lo hi <<<"$([[ "$MODE" == live ]] && echo "11.85 12.0" || echo "0.26 0.31")"
if awk -v u="$(used)" -v lo="$lo" -v hi="$hi" 'BEGIN{exit !(u >= lo && u <= hi)}'; then pass once "spool used $(used) g (want $lo-$hi)"
else fail once "spool used $(used) g, want $lo-$hi"; fi
sum="$(ledger | jq '[.[].best] | add // 0')"
awk -v a="$sum" -v b="$(used)" 'BEGIN{d=a-b; exit !(d < 0.02 && d > -0.02)}' && pass ledger "$(ledger)" || fail ledger "sum $sum, spool used $(used): $(ledger)"
