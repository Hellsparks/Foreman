#!/usr/bin/env bash
# Check that Foreman keeps live status after a Klipper firmware restart and after a
# Moonraker restart: set a nozzle target on the printer, then read it back via Foreman.
# Test printers only (it restarts firmware and heats the nozzle, then sets it back to 0).
#   scripts/moonraker-reconnect-check.sh 7 http://10.0.0.11:7125
# Needs a server on 9090 (cargo server).
# Refuses to run while the printer is printing or paused: a restart would kill that job.
set -euo pipefail
id="$1"; mr="$2"
root="$(cd "$(dirname "$0")/.." && pwd)"

job="$(curl -s -m 5 "$mr/printer/objects/query?print_stats=state" | grep -oE '"state": ?"[a-z]+"' | grep -oE '[a-z]+"$' | tr -d '"')"
if [[ "$job" == "printing" || "$job" == "paused" ]]; then
  echo "printer is $job: not restarting it (never touch a job you didn't start)"; exit 1
fi

wait_ready() {
  for _ in $(seq 1 60); do
    curl -s -m 2 "$mr/printer/info" | grep -q '"state":"ready"' && return 0
    sleep 1
  done
  echo "klipper not ready after 60 s"; return 1
}

check() {  # $1 = label, $2 = target
  curl -s -m 10 -X POST "$mr/printer/gcode/script?script=SET_HEATER_TEMPERATURE%20HEATER=extruder%20TARGET=$2" >/dev/null
  sleep 3
  got="$("$root/scripts/api-get.sh" "/api/printers/$id/status" | grep -oE '"(state|target)":("[a-z]+"|[0-9.]+)' | tr '\n' ' ')"
  echo "$1: set target $2 -> foreman $got"
}

check "before" 150
curl -s -m 10 -X POST "$mr/printer/firmware_restart" >/dev/null; sleep 2; wait_ready; sleep 3
check "after firmware_restart" 160
curl -s -m 10 -X POST "$mr/server/restart" >/dev/null; sleep 3; wait_ready; sleep 40
check "after moonraker restart" 170
curl -s -m 10 -X POST "$mr/printer/gcode/script?script=SET_HEATER_TEMPERATURE%20HEATER=extruder%20TARGET=0" >/dev/null
