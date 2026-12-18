#!/usr/bin/env bash
# Find the project setting that makes OrcaSlicer crash on a 3MF: remove halves of
# Metadata/project_settings.config until one key is left whose removal stops the crash.
# Each step is one Orca run via scripts/orca-3mf-probe.sh. Scratch only.
#
#   bash scripts/orca-3mf-bisect.sh <file.3mf> [extra orca args…]
#
# Extra args go to every Orca run. Presets copied in from the datadir are under
# .dev-logs/scratch/orca-probe/try_/datadir/ (the probe's copy for try.3mf).
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
src="${1:?3mf file}"; shift
extra=("$@")
dir="$root/.dev-logs/scratch/orca-bisect"
rm -rf "$dir"; mkdir -p "$dir/Metadata"
cp "$src" "$dir/orig.3mf"
env -C "$dir" unzip -o -q orig.3mf Metadata/project_settings.config -d orig
cfg="$dir/orig/Metadata/project_settings.config"
mapfile -t keys < <(jq -r 'keys[]' "$cfg")
echo "${#keys[@]} keys"

# crashes <keys to drop…> → 0 if Orca still aborts
crashes() {
  printf '%s\n' "$@" | jq -R . | jq -s . >"$dir/drop.json"
  jq --slurpfile d "$dir/drop.json" 'with_entries(select(.key as $k | ($d[0] | index($k)) | not))' "$cfg" >"$dir/Metadata/project_settings.config"
  cp "$dir/orig.3mf" "$dir/try.3mf"
  env -C "$dir" 7z u -tzip -bso0 -bsp0 try.3mf Metadata/project_settings.config >/dev/null
  out="$(bash "$root/scripts/orca-3mf-probe.sh" "$dir/try.3mf" "${extra[@]}" 2>&1)"
  echo "$out" | grep -q "^exit 134"
}

crashes || { echo "the original does not crash here"; exit 1; }
cand=("${keys[@]}")
while [ "${#cand[@]}" -gt 1 ]; do
  half=$(( ${#cand[@]} / 2 ))
  a=("${cand[@]:0:$half}"); b=("${cand[@]:$half}")
  if crashes "${a[@]}"; then cand=("${b[@]}"); else cand=("${a[@]}"); fi
  echo "${#cand[@]} candidates left"
done
echo "key: ${cand[0]}"
jq -c --arg k "${cand[0]}" '.[$k]' "$cfg" | cut -c1-300
crashes "${cand[0]}" && echo "…but dropping it alone still crashes (several keys interact)" || echo "dropping it alone stops the crash"
