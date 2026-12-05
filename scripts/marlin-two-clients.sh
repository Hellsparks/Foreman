#!/usr/bin/env bash
# Does the Marlin-over-TCP printer keep client A when client B connects?
# Opens A, then B, then both send M105; prints what each one received. A bridge that
# takes one client drops A (A gets nothing after B connected).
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
if ! exec 4<>"/dev/tcp/$HOST/$PORT"; then echo "B: connect refused"; exit 0; fi
timeout 6 cat <&4 >"$OUT/client-b.txt" &
B=$!
sleep 1
printf 'M105\n' >&3 2>/dev/null || echo "A: write failed (closed)"
printf 'M105\n' >&4
sleep 3
kill "$A" "$B" 2>/dev/null
exec 3<&- 3>&- 4<&- 4>&-
echo "A got: $(grep -c 'T:' "$OUT/client-a.txt") temperature line(s); B got: $(grep -c 'T:' "$OUT/client-b.txt")"
