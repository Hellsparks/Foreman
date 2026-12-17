#!/usr/bin/env bash
# OrcaSlicer CLI probe (docs/orca-probe.md). Read-only: touches no printer.
# Needs the private datadir .dev-logs/orca/datadir with system/*.opc copied from
# the installed Orca and stub presets under datadir/user/default/<type>/.
# Usage: bash scripts/orca-probe.sh
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
O="$ROOT/.dev-logs/orca"
U="$O/datadir/user/default"
RUN=(bash "$ROOT/scripts/orca-run.sh")

A1M="$U/machine/probe A1 machine.json"
A1P="$U/process/probe A1 process.json"
A1F="$U/filament/probe A1 filament.json"
KM="$U/machine/probe Klipper machine.json"
KP="$U/process/probe Klipper process.json"
KF="$U/filament/probe Klipper filament.json"
OWN="$U/machine/A1 0.4 - Foreman.json"
SWATCH="$ROOT/crates/foreman-swatch/assets/swatch_base.stl"

slice() { # name machine process filament model [extra args...]
  local name="$1" m="$2" p="$3" f="$4" model="$5"; shift 5
  rm -rf "$O/out-$name"; mkdir -p "$O/out-$name"
  "${RUN[@]}" "$name" --load-settings "$m;$p" --load-filaments "$f" "$@" \
    --slice "${S:-0}" --export-3mf "$name.gcode.3mf" --export-statistics \
    --outputdir "$O/out-$name" "$model"
}

slice a1 "$A1M" "$A1P" "$A1F" "$O/cube20.stl" --arrange 1
slice sim "$KM" "$KP" "$KF" "$O/cube20.stl" --arrange 1
slice own "$OWN" "$A1P" "$A1F" "$O/cube20.stl" --arrange 1
# --repetitions is refused with --slice 0 ("can not set repetitions when slice all")
S=0 slice rep40 "$A1M" "$A1P" "$A1F" "$O/cube20.stl" --arrange 1 --repetitions 40
S=1 slice rep40p1 "$A1M" "$A1P" "$A1F" "$O/cube20.stl" --arrange 1 --repetitions 40
slice clone40 "$A1M" "$A1P" "$A1F" "$O/cube20.stl" --clone-objects 40 --arrange 1
slice clone150 "$A1M" "$A1P" "$A1F" "$O/cube20.stl" --clone-objects 150 --arrange 1
"${RUN[@]}" inspect-l --inspect-mesh "$O/lpart.stl"
slice lface "$A1M" "$A1P" "$A1F" "$O/lpart.stl" --ground-face-point 5,10,40 --arrange 1
"${RUN[@]}" inspect-swatch --inspect-mesh "$SWATCH"
slice swatch "$A1M" "$A1P" "$A1F" "$SWATCH" --arrange 0
slice swatch-arr "$A1M" "$A1P" "$A1F" "$SWATCH" --arrange 1
"${RUN[@]}" settings-a1 --load-settings "$A1M;$A1P" --load-filaments "$A1F" \
  --export-settings "$O/settings-a1.json" "$O/cube20.stl"
