#!/usr/bin/env bash
# Run a test N times from a copy of its test binary under heavy load, to show it is
# not timing-dependent. The load is niced busy loops (2x the CPU threads) for the whole
# run, plus a niced check-all at the start. Only one build runs at a time: the test
# binary is built first (niced) and copied.
#   bash scripts/flake-loop.sh [package] [test filter] [runs]
#   bash scripts/flake-loop.sh foreman-server test_path_ 50
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2
PKG="${1:-foreman-server}"; FILTER="${2:-test_path_}"; RUNS="${3:-50}"
SCR="$ROOT/.dev-logs/scratch"; mkdir -p "$SCR"
NICE=(nice -n 19 ionice -c3)

BIN="$("${NICE[@]}" cargo test -p "$PKG" --lib --no-run --message-format=json 2>/dev/null \
  | grep -o '"executable":"[^"]*"' | tail -1 | cut -d'"' -f4)"
[ -x "$BIN" ] || { echo "no test binary"; exit 2; }
cp "$BIN" "$SCR/flake-bin"

HOGS=()
for _ in $(seq 1 $(($(nproc) * 2))); do
  nice -n 19 sh -c 'while :; do :; done' & HOGS+=($!)
done
trap 'kill "${HOGS[@]}" 2>/dev/null' EXIT
"${NICE[@]}" bash "$ROOT/scripts/dev-check.sh" >"$SCR/flake-checkall.log" 2>&1 &
CHECK=$!
sleep 5
echo "load (start): $(cut -d' ' -f1-3 /proc/loadavg), $(nproc) threads, ${#HOGS[@]} busy loops"
pass=0; fail=0
for i in $(seq 1 "$RUNS"); do
  if "${NICE[@]}" "$SCR/flake-bin" "$FILTER" --test-threads=4 >"$SCR/flake-run.log" 2>&1; then pass=$((pass + 1)); else fail=$((fail + 1)); cp "$SCR/flake-run.log" "$SCR/flake-fail-$i.log"; fi
done
echo "load (end):   $(cut -d' ' -f1-3 /proc/loadavg)"
echo "check-all still running at the end: $(kill -0 $CHECK 2>/dev/null && echo yes || echo no)"
echo "runs: $RUNS  pass: $pass  fail: $fail"
kill "${HOGS[@]}" 2>/dev/null; wait $CHECK; echo "check-all exit: $?"
[ "$fail" -eq 0 ]
