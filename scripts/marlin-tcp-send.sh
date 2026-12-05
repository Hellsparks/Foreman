#!/usr/bin/env bash
# Send G-code lines to a Marlin-over-TCP printer and print what it answers.
#   bash scripts/marlin-tcp-send.sh [--wait SECS] "M115" "M27" ...
# Host/port from test-printers.local.toml [ender3-sim] (or MARLIN_HOST / MARLIN_PORT).
# Each line is sent without line numbers; output is everything the printer sends
# back until SECS (default 3) after the last line. Use read-only commands on
# printers you didn't start a job on.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
val() { awk -v s="[$1]" -v k="$2" '$0==s{f=1;next} /^\[/{f=0} f && $1==k {sub(/^[^=]*= *"?/,""); sub(/"? *$/,""); print; exit}' "$TOML"; }
WAIT=3
if [ "${1:-}" = "--wait" ]; then WAIT="$2"; shift 2; fi
HOST="${MARLIN_HOST:-$(val ender3-sim host)}"
PORT="${MARLIN_PORT:-$(val ender3-sim port)}"
OUT="$ROOT/.dev-logs/scratch/marlin-tcp-send.txt"
mkdir -p "$(dirname "$OUT")"
exec 3<>"/dev/tcp/$HOST/$PORT" || { echo "connect to $HOST:$PORT failed"; exit 1; }
timeout $((WAIT + 2 * $#)) cat <&3 >"$OUT" &
CAT=$!
sleep 0.5
for l in "$@"; do printf '%s\n' "$l" >&3; sleep 1; done
sleep "$WAIT"
kill "$CAT" 2>/dev/null
exec 3<&- 3>&-
cat "$OUT"
