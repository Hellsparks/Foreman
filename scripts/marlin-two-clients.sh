#!/usr/bin/env bash
# Does the Marlin-over-TCP printer take a second client while one is connected?
# Opens client A (idle), then B sends M105; prints what each one received.
#   bash scripts/marlin-two-clients.sh
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOML="$ROOT/test-printers.local.toml"
val() { awk -v s="[$1]" -v k="$2" '$0==s{f=1;next} /^\[/{f=0} f && $1==k {sub(/^[^=]*= *"?/,""); sub(/"? *$/,""); print; exit}' "$TOML"; }
HOST="$(val ender3-sim host)"; PORT="$(val ender3-sim port)"
OUT="$ROOT/.dev-logs/scratch"; mkdir -p "$OUT"
exec 3<>"/dev/tcp/$HOST/$PORT" || { echo "A: connect failed"; exit 1; }
timeout 8 cat <&3 >"$OUT/client-a.txt" &
A=$!
sleep 1
printf 'M105\n' >&3
sleep 1
if exec 4<>"/dev/tcp/$HOST/$PORT"; then
  timeout 5 cat <&4 >"$OUT/client-b.txt" &
  B=$!
  sleep 1
  printf 'M105\n' >&4
  sleep 3
  kill "$B" 2>/dev/null
  exec 4<&- 4>&-
  echo "B connected; B got: $(tr '\n' ' ' <"$OUT/client-b.txt")"
else
  echo "B: connect refused"
fi
sleep 1
kill "$A" 2>/dev/null
exec 3<&- 3>&-
echo "A got: $(tr '\n' ' ' <"$OUT/client-a.txt")"
