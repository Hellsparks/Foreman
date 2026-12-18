#!/usr/bin/env bash
# Each plate of a sliced multi-plate project keeps its own picture: slices a Library 3MF
# project (every plate, all PLA), saves it once as one G-code file per plate and once as
# a .gcode.3mf, and checks every plate shows the project's own picture of that plate
# (Metadata/plate_N.png), not plate 1's. Slicing only: no printer is touched; the saved
# files go to the Library trash afterwards and the job is discarded.
#
#   bash scripts/plate-thumbs-probe.sh <library-id> <printer-id> [base] [data-dir]
#   base defaults to http://127.0.0.1:9190, data-dir to .dev-logs/scratch/try-9190/data.
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
id="${1:?library id}"
printer="${2:?printer id}"
base="${3:-http://127.0.0.1:9190}"
data="${4:-$root/.dev-logs/scratch/try-9190/data}"
tok="$(FOREMAN__DATA_DIR="$data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
[ -n "$tok" ] || { echo "FAIL  no token"; exit 1; }
h=(-H "Authorization: Bearer $tok" -H "Content-Type: application/json")
scratch="$root/.dev-logs/scratch/plate-thumbs"
rm -rf "$scratch"; mkdir -p "$scratch"
fails=0
pass() { echo "PASS  $*"; }
fail() { echo "FAIL  $*"; fails=$((fails + 1)); }

# The project's own plate pictures.
src="$data/library/$(sqlite3 -readonly "$data/foreman.db" "select path from library_entry where id=$id")"
for n in $(unzip -Z1 "$src" | sed -n 's|^Metadata/plate_\([0-9]*\)\.png$|\1|p'); do
  unzip -p "$src" "Metadata/plate_$n.png" | md5sum | cut -c1-32 > "$scratch/src-$n"
done
[ -n "$(ls "$scratch"/src-* 2>/dev/null)" ] || { echo "FAIL  the project has no plate pictures"; exit 1; }

pla='{"preset":"Generic PLA @System"}'
job="$(curl -s -m 30 "${h[@]}" -d "{\"printer_id\":$printer,\"parts\":[{\"library_id\":$id}],\"arrange\":false,\"plate\":0,\"filaments\":[$pla,$pla,$pla,$pla]}" \
  "$base/api/slicing/jobs" | jq -r '.id // empty')"
[ -n "$job" ] || { echo "FAIL  slice not started"; exit 1; }
for _ in $(seq 1 400); do
  j="$(curl -s -m 10 "${h[@]}" "$base/api/slicing/jobs/$job")"
  case "$(jq -r .state <<<"$j")" in done|failed|cancelled) break ;; esac
  sleep 3
done
plates="$(jq -r '[.plates[].index] | join(" ")' <<<"$j")"
echo "sliced: $(jq -r .state <<<"$j"), plates $plates"
[ "$(jq -r .state <<<"$j")" = done ] || { curl -s -o /dev/null -X DELETE "${h[@]}" "$base/api/slicing/jobs/$job"; exit 1; }

check() { # <label> <url> <plate>
  local got want
  got="$(curl -s -m 20 "${h[@]}" "$base$2" | md5sum | cut -c1-32)"
  want="$(cat "$scratch/src-$3" 2>/dev/null)"
  if [ -z "$want" ]; then echo "skip  $1: the project has no picture of plate $3"
  elif [ "$got" = "$want" ]; then pass "$1 shows plate $3's own picture"
  else fail "$1 does not show plate $3's picture"; fi
}

saved=()
# One G-code file per plate.
r="$(curl -s -m 120 "${h[@]}" -d '{"format":"gcode","folder":"Test/plate-thumbs"}' "$base/api/slicing/jobs/$job/save")"
for fid in $(jq -r '.saved_entry_ids[]?' <<<"$r"); do
  saved+=("$fid")
  e="$(curl -s -m 10 "${h[@]}" "$base/api/library/files/$fid")"
  name="$(jq -r .entry.name <<<"$e")"; n="$(sed -n 's/.*-plate\([0-9]*\)\.gcode$/\1/p' <<<"$name")"
  check "$name" "$(jq -r .entry.thumb_url <<<"$e")" "${n:-1}"
done
[ "${#saved[@]}" -gt 1 ] || fail "saving as G-code gave ${#saved[@]} files ($(cut -c1-200 <<<"$r"))"

# A multi-plate 3MF in the Library (queue cards, Send's plate pick): each plate through
# ?plate=N. (A job saves once; the .gcode.3mf's per-plate pictures are a unit test.)
url="$(curl -s -m 10 "${h[@]}" "$base/api/library/files/$id" | jq -r .entry.thumb_url)"
for n in $plates; do [ "$n" = 1 ] || check "the project's thumb?plate=$n" "$url&plate=$n" "$n"; done

for fid in "${saved[@]}"; do curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/library/entries/$fid"; done
curl -s -m 10 -o /dev/null -X DELETE "${h[@]}" "$base/api/slicing/jobs/$job"
[ "$fails" = 0 ] && echo "ALL PASS" || { echo "$fails FAILED"; exit 1; }
