#!/usr/bin/env bash
# READ-ONLY on the printers. Restarts the dev server and records what it says about one
# printer from the first answer on: every change of its state in GET /api/printers, polled
# about 10 times a second, with the time since the server answered. Until the printer's
# first report the state must be "no status yet" (shown as connecting), never "idle" early.
#   bash scripts/startup-state-watch.sh 4        printer id, 25 s
#   bash scripts/startup-state-watch.sh 4 60     for 60 s
set -u
ROOT="$(git rev-parse --show-toplevel)"
ID="${1:?printer id}"; SECS="${2:-25}"
BASE="http://127.0.0.1:9090"
bash "$ROOT/scripts/server-restart.sh" --stop >/dev/null
token="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
bash "$ROOT/scripts/server-restart.sh" >"$ROOT/.dev-logs/scratch/startup-restart.log" 2>&1 &
restart=$!
until curl -sf -m 1 "$BASE/api/health" >/dev/null; do
  kill -0 "$restart" 2>/dev/null || { cat "$ROOT/.dev-logs/scratch/startup-restart.log"; exit 1; }
  sleep 0.05
done
start="$(date +%s%3N)"; last="unset"; polls=0
while now="$(date +%s%3N)"; (( now - start < SECS * 1000 )); do
  s="$(curl -s -m 2 -H "Authorization: Bearer $token" "$BASE/api/printers" | jq -r --argjson i "$ID" \
    '.[] | select(.id == $i) | if .status == null then "\(.name): no status yet" else "\(.name): \(.status.state) (progress \(.status.progress), file \(.status.filename), nozzle \(.status.nozzle.actual))" end')"
  polls=$((polls + 1))
  state="${s%% (*}"
  if [[ "$state" != "$last" ]]; then printf '%6d ms  %s\n' "$((now - start))" "$s"; last="$state"; fi
  sleep 0.08
done
wait "$restart"
echo "$polls polls; server left running"
