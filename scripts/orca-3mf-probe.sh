#!/usr/bin/env bash
# Slice one 3MF with the Flatpak OrcaSlicer by hand, to see where Orca fails on a
# project file. Throwaway output in .dev-logs/scratch/orca-probe/<name>/; no printer.
#
#   bash scripts/orca-3mf-probe.sh <file.3mf> [extra orca args…]
#
# With no extra args Orca uses only the project's own settings (plus
# --allow-newer-file). Pass e.g. `--load-settings "m.json;p.json"` to add presets.
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
src="${1:?3mf file}"; shift
name="$(basename "$src" .3mf | tr -c 'A-Za-z0-9._-' '_')"
dir="$root/.dev-logs/scratch/orca-probe/$name"
rm -rf "$dir"; mkdir -p "$dir/out"
cp "$src" "$dir/model.3mf"
# Orca's system presets: a copy of the test server's datadir (ORCA_DATADIR to override).
dd="${ORCA_DATADIR:-$root/.dev-logs/scratch/try-9190/data/orca}"
[ -d "$dd" ] && cp -a --reflink=auto "$dd" "$dir/datadir"
env -C "$dir" timeout 600 nice -n 19 flatpak run --filesystem="$dir" com.orcaslicer.OrcaSlicer \
  --datadir "$dir/datadir" --allow-newer-file "$@" \
  --slice 0 --outputdir "$dir/out" "$dir/model.3mf" >"$dir/stdout.log" 2>"$dir/stderr.log"
echo "exit $?"
cat "$dir/out/result.json" 2>/dev/null | head -20 || true
grep -E "Assertion|error|Version Check" "$dir/stderr.log" "$dir/stdout.log" | head -5
[ -f "$dir/00000.log" ] && grep -v '^$' "$dir/00000.log" | tail -12
ls "$dir/out"
