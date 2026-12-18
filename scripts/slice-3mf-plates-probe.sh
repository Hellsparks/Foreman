#!/usr/bin/env bash
# How many plates a Library 3MF project slices into, with Auto-arrange on and off.
# Slicing only: no printer is touched, and each job is discarded afterwards.
#
#   bash scripts/slice-3mf-plates-probe.sh <library-id> <printer-id> [plate] [arrange-modes] [base] [data-dir]
#   plate: 0 = every plate (default); arrange-modes: "true false" (default), or one of them.
#   base defaults to http://127.0.0.1:9090, data-dir to ~/.local/share/foreman (for the token).
#   FILAMENTS='[{"preset":"Generic PLA @System"},…]' sends those filaments (one per project slot).
set -uo pipefail
id="${1:?library id}"
printer="${2:?printer id}"
plate="${3:-0}"
modes="${4:-true false}"
base="${5:-http://127.0.0.1:9090}"
data="${6:-$HOME/.local/share/foreman}"
bin="$HOME/.local/opt/foreman/usr/bin/foreman-server"
[ -x "$bin" ] || bin="$(cd "$(dirname "$0")/.." && pwd)/target/debug/foreman-server"
tok="$(FOREMAN__DATA_DIR="$data" "$bin" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
h=(-H "Authorization: Bearer $tok" -H "Content-Type: application/json")
for arrange in $modes; do
  job="$(curl -s -m 30 "${h[@]}" -d "{\"printer_id\":$printer,\"parts\":[{\"library_id\":$id}],\"arrange\":$arrange,\"plate\":$plate,\"filaments\":${FILAMENTS:-[]}}" \
    "$base/api/slicing/jobs" | jq -r '.id // empty')"
  [ -n "$job" ] || { echo "FAIL  arrange=$arrange: slice not started"; continue; }
  for _ in $(seq 1 300); do
    j="$(curl -s -m 10 "${h[@]}" "$base/api/slicing/jobs/$job")"
    case "$(jq -r .state <<<"$j")" in done|failed|cancelled) break ;; esac
    sleep 3
  done
  echo "arrange=$arrange: $(jq -c '{state, plates: [.plates[].index], refused: [(.refused // [])[] | .index], error}' <<<"$j" | cut -c1-300)"
  # KEEP=1 leaves the job (its folder is <data-dir>/slicing/<id>) to look inside.
  if [ -n "${KEEP:-}" ]; then echo "kept job $job"; else curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/slicing/jobs/$job"; fi
done
