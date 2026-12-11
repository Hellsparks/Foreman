#!/usr/bin/env bash
# A1 housekeeping (owner-approved 2026-12-11): delete ONLY
#   /foreman/knob-<hex>.gcode.3mf   (the old random-name duplicates; never foreman-*.gcode.3mf)
#   /cache/knob_foreman_test.gcode.3mf   (the dev-script test file)
# and check that nothing else on the card changed. The /foreman/ files go through Foreman's own
# storage API (its policy allows deletes there); the one /cache file goes by FTPS DELE, by exact name.
# Needs the server on :9090. Refuses to run while the A1 is printing from either folder.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCR="$ROOT/.dev-logs/scratch"; mkdir -p "$SCR"
BASE="http://127.0.0.1:9090"
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
H=(-H "Authorization: Bearer $T")
cfg() { sed -n '/^\[bambu-a1\]/,/^\[/p' "$ROOT/test-printers.local.toml" | grep -E "^$1" | head -1 | sed -E 's/^[^=]*=[[:space:]]*"?([^"]*)"?.*/\1/'; }
HOST="$(cfg host)"; CODE="$(cfg access_code)"
ftp() { curl -s -S -m 30 -k --ssl-reqd -K <(printf 'user = "bblp:%s"\n' "$CODE") "$@"; }
fail=0; ok() { if [ "$1" = 0 ]; then echo "PASS  $2"; else echo "FAIL  $2"; fail=1; fi; }

state="$(curl -s "${H[@]}" "$BASE/api/printers" | jq -r '.[]|select(.id==4)|.status.state + " " + (.status.filename // "")')"
echo "A1: $state"
case "$state" in
  printing*knob-*|printing*knob_foreman_test*) echo "FAIL  printing from a file to delete"; exit 1;;
esac

ftp -l "ftps://$HOST:990/" | sort > "$SCR/hk-root-before.txt"
ftp -l "ftps://$HOST:990/cache/" | sort > "$SCR/hk-cache-before.txt"
curl -s "${H[@]}" "$BASE/api/printers/4/storage?path=foreman" | jq -r '.entries[].name' | sort > "$SCR/hk-foreman-before.txt"

# Exactly these: knob-<8 hex>.gcode.3mf in /foreman/.
grep -E '^knob-[0-9a-f]{8}\.gcode\.3mf$' "$SCR/hk-foreman-before.txt" > "$SCR/hk-foreman-delete.txt"
echo "to delete in /foreman/: $(tr '\n' ' ' < "$SCR/hk-foreman-delete.txt")"
if [ -s "$SCR/hk-foreman-delete.txt" ]; then
  body="$(jq -Rn '[inputs|"foreman/"+.]|{paths:.}' < "$SCR/hk-foreman-delete.txt")"
  r="$(curl -s "${H[@]}" -X POST -H 'Content-Type: application/json' -d "$body" "$BASE/api/printers/4/storage/delete")"
  echo "delete -> $r"
fi
if grep -qx 'knob_foreman_test.gcode.3mf' "$SCR/hk-cache-before.txt"; then
  ftp -Q "-DELE /cache/knob_foreman_test.gcode.3mf" "ftps://$HOST:990/" >/dev/null
  echo "DELE /cache/knob_foreman_test.gcode.3mf sent"
fi

ftp -l "ftps://$HOST:990/" | sort > "$SCR/hk-root-after.txt"
ftp -l "ftps://$HOST:990/cache/" | sort > "$SCR/hk-cache-after.txt"
curl -s "${H[@]}" "$BASE/api/printers/4/storage?path=foreman" | jq -r '.entries[].name' | sort > "$SCR/hk-foreman-after.txt"

diff "$SCR/hk-foreman-before.txt" "$SCR/hk-foreman-after.txt" | grep '^[<>]' | sed 's/^/foreman: /'
diff "$SCR/hk-cache-before.txt" "$SCR/hk-cache-after.txt" | grep '^[<>]' | sed 's/^/cache:   /'
diff "$SCR/hk-root-before.txt" "$SCR/hk-root-after.txt" >/dev/null; ok $? "SD root unchanged"
[ "$(diff "$SCR/hk-cache-before.txt" "$SCR/hk-cache-after.txt" | grep -c '^[<>]')" -le 1 ]; ok $? "/cache changed by at most the one test file"
! grep -q 'knob' "$SCR/hk-foreman-after.txt"; ok $? "no knob-* left in /foreman/"
grep -q '^foreman-3ff628923e7b.gcode.3mf$' "$SCR/hk-foreman-after.txt"; ok $? "the running foreman-* file is untouched"
! grep -qx 'knob_foreman_test.gcode.3mf' "$SCR/hk-cache-after.txt"; ok $? "test file gone from /cache"
exit $fail
