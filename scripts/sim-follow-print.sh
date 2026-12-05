#!/usr/bin/env bash
# Sim only: while a print runs, sample Klipper's state, Foreman's API status and
# the Sim card on the desktop app's Fleet page (read from the DOM), until the
# print ends or a timeout. Snapshots of the Fleet page go to .dev-logs/scratch/.
#   scripts/sim-follow-print.sh [timeout-seconds]
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
E=(node "$ROOT/scripts/desk-eval.cjs")
limit="${1:-300}"
"${E[@]}" eval "main" "(async () => { history.pushState({}, '', '/fleet'); dispatchEvent(new PopStateEvent('popstate')); await new Promise(r => setTimeout(r, 1500)); return location.pathname; })()" >/dev/null
card() {
  "${E[@]}" eval "main" "(() => { const el = [...document.querySelectorAll('article, [class*=card], [class*=row]')].filter(e => /\\bSim\\b/.test(e.textContent) && e.textContent.length < 400).sort((a, b) => a.textContent.length - b.textContent.length)[0]; return el ? el.textContent.replace(/\\s+/g, ' ').trim().slice(0, 160) : 'no Sim card'; })()"
}
start=$(date +%s); n=0
while :; do
  k=$(curl -s "http://10.0.0.11:7125/printer/objects/query?print_stats&virtual_sdcard" | jq -r '.result.status | "\(.print_stats.state) \((.virtual_sdcard.progress*100|floor))%"')
  f=$("$ROOT/scripts/api-call.sh" GET /api/printers/7/status | head -1 | jq -r '"\(.state) \((.progress // 0)*100|floor)% \(.filename // "-" | split("/") | last)"')
  echo "$(date +%T) klipper: $k | foreman api: $f | card: $(card)"
  if (( n % 4 == 0 )); then "${E[@]}" shot "main" "$ROOT/.dev-logs/scratch/fleet-follow-$n.png" >/dev/null; fi
  n=$((n + 1))
  case "$k" in complete*|cancelled*|error*) sleep 4; echo "final card: $(card)"; "${E[@]}" shot "main" "$ROOT/.dev-logs/scratch/fleet-follow-final.png"; break ;; esac
  (( $(date +%s) - start > limit )) && { echo "timeout"; break; }
  sleep 5
done
