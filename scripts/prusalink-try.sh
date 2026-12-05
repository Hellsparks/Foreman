#!/usr/bin/env bash
# MK4-emu (PrusaLink) by hand, for checking the driver against the real firmware.
# Login from test-printers.local.toml [mk4-emu], given to curl on stdin, never printed.
#
#   bash scripts/prusalink-try.sh put LOCAL_FILE NAME   upload to /usb/NAME (overwrite)
#   bash scripts/prusalink-try.sh print NAME            start /usb/NAME, only if IDLE/READY/
#                                                       FINISHED/STOPPED; remembers the job id
#   bash scripts/prusalink-try.sh watch SECONDS         status + job every 3 s
#   bash scripts/prusalink-try.sh cancel                cancel the job `print` started, only
#                                                       if that job is still the current one
#   bash scripts/prusalink-try.sh resume                resume that job, same check
#   bash scripts/prusalink-try.sh rm NAME               delete /usb/NAME
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
STATE="$ROOT/.dev-logs/scratch/prusalink-try.job"
mkdir -p "$ROOT/.dev-logs/scratch"
val() {
  awk -v s="[$1]" -v k="$2" '
    /^\[/ { in_s = ($0 == s); next }
    in_s && $1 == k { sub(/^[^=]*=[ \t]*/, ""); gsub(/^"|"$/, ""); print; exit }' "$TOML"
}
URL="$(val mk4-emu url)"
# pl ARGS...: curl with the Digest login on stdin; prints body then "HTTP <code>".
pl() {
  printf 'user = "%s:%s"\n' "$(val mk4-emu user)" "$(val mk4-emu password)" |
    curl -s -m 120 -K - --digest -w '\nHTTP %{http_code}\n' "$@"
}
state() { pl "$URL/api/v1/status" | head -n -1 | jq -r '.printer.state'; }
job_id() { pl "$URL/api/v1/job" | head -n -1 | jq -r '.id // empty' 2>/dev/null; }

case "${1:-}" in
  put)
    [ -f "${2:-}" ] && [ -n "${3:-}" ] || { echo "put LOCAL_FILE NAME"; exit 2; }
    pl -D - -X PUT -H 'Overwrite: ?1' -H 'Content-Type: application/octet-stream' \
      --data-binary "@$2" "$URL/api/v1/files/usb/$3" ;;
  print)
    s="$(state)"
    case "$s" in IDLE | READY | FINISHED | STOPPED) ;; *) echo "printer is $s: not starting"; exit 1 ;; esac
    pl -X POST "$URL/api/v1/files/usb/${2:?NAME}"
    sleep 3; id="$(job_id)"; echo "job id: ${id:-none}"; [ -n "$id" ] && echo "$id" >"$STATE" ;;
  watch)
    end=$((SECONDS + ${2:-30}))
    while [ $SECONDS -lt $end ]; do
      printf '%s ' "$(date +%T)"
      pl "$URL/api/v1/status" | head -n -1 | jq -c '{p: .printer.state, job, n: .printer.temp_nozzle}'
      sleep 3
    done
    pl "$URL/api/v1/job" ;;
  cancel)
    [ -f "$STATE" ] || { echo "no job started by this script"; exit 1; }
    ours="$(cat "$STATE")"; now="$(job_id)"
    [ -n "$now" ] && [ "$now" = "$ours" ] || { echo "current job '$now' is not ours ($ours): not touching it"; exit 1; }
    pl -X DELETE "$URL/api/v1/job/$ours" ;;
  resume)
    [ -f "$STATE" ] || { echo "no job started by this script"; exit 1; }
    ours="$(cat "$STATE")"; now="$(job_id)"
    [ -n "$now" ] && [ "$now" = "$ours" ] || { echo "current job '$now' is not ours ($ours): not touching it"; exit 1; }
    pl -X PUT "$URL/api/v1/job/$ours/resume" ;;
  rm) pl -X DELETE "$URL/api/v1/files/usb/${2:?NAME}" ;;
  *) sed -n '2,12p' "$0"; exit 2 ;;
esac
