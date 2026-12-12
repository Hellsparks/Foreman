#!/usr/bin/env bash
# Every simulator e2e, one after another (they share ports 9291/7912 and Ender3-sim takes
# one connection, so never in parallel). The owner's server must be stopped. Prints each
# run's PASS/FAIL lines and a summary; full output in .dev-logs/scratch/all-sims/.
#   bash scripts/e2e-all-sims.sh            all of them (about 30 min)
#   bash scripts/e2e-all-sims.sh ender3     only the runs whose name contains "ender3"
set -u
ROOT="$(git rev-parse --show-toplevel)"
OUT="$ROOT/.dev-logs/scratch/all-sims"
ONLY="${1:-}"
mkdir -p "$OUT"
summary=(); bad=0
run() {
  local name="$1"; shift
  [[ -n "$ONLY" && "$name" != *"$ONLY"* ]] && return
  echo "== $name"
  if bash "$@" >"$OUT/$name.log" 2>&1; then summary+=("PASS  $name"); else summary+=("FAIL  $name"); bad=1; fi
  grep -E '^(PASS|FAIL|RESULT)' "$OUT/$name.log" | cut -c1-220
}
S="$ROOT/scripts"
run octoprint "$S/e2e-sim.sh" octoprint-sim
run octoprint-plugin "$S/e2e-sim.sh" octoprint-sim --plugin
run ender3 "$S/e2e-sim.sh" ender3-sim
run ender3-lost "$S/e2e-marlin-lost.sh"
run sim "$S/e2e-sim.sh"
for mode in link-up link-late forced live enough; do
  run "usage-$mode" "$S/e2e-usage-sim.sh" "$mode"
done
run usage-check "$S/usage-check.sh"
echo "== summary"
printf '%s\n' "${summary[@]}"
exit "$bad"
