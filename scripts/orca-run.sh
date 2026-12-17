#!/usr/bin/env bash
# One OrcaSlicer CLI run for the Orca probe (docs/orca-probe.md).
# Usage: bash scripts/orca-run.sh <name> <orca args...>
# Finds Orca on PATH first, then the Flatpak; runs it niced with the private
# datadir .dev-logs/orca/datadir; writes .dev-logs/orca/<name>.log and prints
# exit code and wall time.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
O="$ROOT/.dev-logs/orca"
name="$1"; shift
mkdir -p "$O"

if command -v orca-slicer >/dev/null 2>&1; then
  ORCA=(orca-slicer)
elif flatpak info com.orcaslicer.OrcaSlicer >/dev/null 2>&1; then
  ORCA=(flatpak run --filesystem="$O" --command=orca-slicer com.orcaslicer.OrcaSlicer)
else
  echo "no OrcaSlicer found" >&2; exit 2
fi

start=$(date +%s%N)
nice -n 19 ionice -c3 "${ORCA[@]}" --datadir "$O/datadir" "$@" >"$O/$name.log" 2>&1
code=$?
end=$(date +%s%N)
ms=$(( (end - start) / 1000000 ))
printf '%s exit=%d wall=%d.%03ds\n' "$name" "$code" $((ms / 1000)) $((ms % 1000))
exit 0
