#!/usr/bin/env bash
# Sim only: give Sim's Moonraker a [spoolman] section so Foreman can set its active
# spool (the Send dialog's inline spool load, scripts/e2e-sim.sh). The server URL is
# Sim's own localhost, where nothing listens: Moonraker stays "not connected" and
# never reports usage to any Spoolman. Idempotent; waits while Sim is printing,
# then restarts Moonraker and waits for Klipper to be ready.
#   bash scripts/sim-enable-spoolman.sh
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mr="http://10.0.0.11:7125"

state() { curl -s -m 5 "$mr/printer/objects/query?print_stats" | jq -r '.result.status.print_stats.state'; }
for _ in $(seq 1 120); do
  case "$(state)" in printing|paused) sleep 5 ;; *) break ;; esac
done
case "$(state)" in printing|paused) echo "Sim still busy; not restarting Moonraker"; exit 1 ;; esac

if curl -s -m 5 "$mr/server/spoolman/spool_id" | jq -e '.result' >/dev/null; then
  echo "Sim already has [spoolman]"; exit 0
fi
"$here/sim-ssh.sh" 'grep -q "^\[spoolman\]" ~/printer_data/config/moonraker.conf || printf "\n# Foreman e2e (scripts/sim-enable-spoolman.sh): lets Foreman set the active spool.\n[spoolman]\nserver: http://127.0.0.1:7912\n" >> ~/printer_data/config/moonraker.conf'
curl -s -m 10 -X POST "$mr/server/restart" >/dev/null || true
for _ in $(seq 1 60); do
  sleep 2
  if curl -s -m 2 "$mr/server/spoolman/spool_id" | jq -e '.result' >/dev/null 2>&1 \
    && curl -s -m 2 "$mr/printer/info" | grep -q '"state": *"ready"'; then
    echo "Sim: [spoolman] on, klipper ready; $(curl -s -m 2 "$mr/server/spoolman/status" | jq -c .result)"
    exit 0
  fi
done
echo "Moonraker did not come back with [spoolman]"; exit 1
