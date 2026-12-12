#!/usr/bin/env bash
# Corrects one ended job's duration to unknown through the API of the running dev server,
# and prints the job, its printer's 30-day statistics and its maintenance counters before
# and after.
#   bash scripts/job-duration-unknown.sh 29
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"
JOB="${1:?job id}"
BASE="http://127.0.0.1:9090"
token="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null)"
api() { curl -sS -m 10 -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }
pid="$(api GET "/api/jobs/$JOB" | jq -r '.printer_id')"
from="$(date -u -d '30 days ago' +%F)"
show() {
  echo "== $1"
  api GET "/api/jobs/$JOB" | jq -c '{id, printer_name, duration_secs, end, outcome}'
  api GET "/api/jobs/stats?from=$from" | jq -c --argjson p "$pid" \
    '{all_printers_hours: .hours, this_printer: (.printers[] | select(.printer_id == $p))}'
  api GET "/api/maintenance?printer_id=$pid" | jq -c '(.tasks // .)[]? | {task: (.task.name // .name), progress}'
}
show before
api PUT "/api/jobs/$JOB/duration" '{"duration_secs":null}' >/dev/null
show after
