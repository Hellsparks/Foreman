#!/usr/bin/env bash
# A1 live test (owner said "A1 go"): upload a tiny dummy file into /foreman/ on the
# printer's SD card through Foreman's own API, check it is there, download it back,
# delete it, check it is gone, and check the rest of the card did not change.
# Moves nothing, heats nothing, prints nothing. Needs the server on :9090 (scripts/server-restart.sh).
#   bash scripts/bambu-a1-dummy.sh [printer name, default bambu]
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="http://127.0.0.1:9090"
NAME="${1:-bambu}"
SCR="$ROOT/.dev-logs/scratch"; mkdir -p "$SCR"
T="$("$ROOT/target/debug/foreman-server" dev-token 2>/dev/null | tail -1)"
H=(-H "Authorization: Bearer $T")
fail=0
ok() { if [ "$1" = 0 ]; then echo "PASS  $2"; else echo "FAIL  $2"; fail=1; fi; }

ID="$(curl -s "${H[@]}" "$BASE/api/locations" | grep -o "\"name\":\"$NAME\",\"printer_id\":[0-9]*" | grep -o '[0-9]*$')"
[ -n "$ID" ] || { echo "FAIL  printer $NAME not browsable"; exit 1; }
echo "printer $NAME = id $ID"
state="$(curl -s "${H[@]}" "$BASE/api/printers" | grep -o "\"id\":$ID,[^}]*" | head -1 >/dev/null; curl -s "${H[@]}" "$BASE/api/locations" | grep -o "\"name\":\"$NAME\"[^}]*" | grep -o '"state":"[a-z]*"')"
echo "state: $state"
case "$state" in *idle*) ;; *) echo "FAIL  printer is not idle, stopping"; exit 1;; esac

root_names() { curl -s "${H[@]}" "$BASE/api/printers/$ID/storage?path=" | grep -o '"name":"[^"]*"' | sort; }
root_names | grep -v '"name":"foreman"' > "$SCR/a1-root-before.txt"

FN="foreman-dummy-$(date +%s).txt"
printf 'foreman dummy %s\n' "$FN" > "$SCR/$FN"
code="$(curl -s -o "$SCR/a1-upload.json" -w '%{http_code}' "${H[@]}" -F "file=@$SCR/$FN" "$BASE/api/printers/$ID/storage/upload?path=foreman")"
echo "upload -> HTTP $code $(cat "$SCR/a1-upload.json" | head -c 200)"
[ "$code" = 200 ] || [ "$code" = 201 ]; ok $? "upload to /foreman/"

curl -s "${H[@]}" "$BASE/api/printers/$ID/storage?path=foreman" | grep -q "\"name\":\"$FN\""; ok $? "listed in /foreman/"
curl -s "${H[@]}" "$BASE/api/printers/$ID/storage/download?path=foreman/$FN" -o "$SCR/a1-dl.txt"
cmp -s "$SCR/$FN" "$SCR/a1-dl.txt"; ok $? "download matches"

# Outside /foreman/ is refused (no file there is named like this; nothing is touched).
r="$(curl -s "${H[@]}" -X POST -H 'Content-Type: application/json' -d "{\"paths\":[\"$FN\"]}" "$BASE/api/printers/$ID/storage/delete")"
echo "delete outside /foreman/ -> $r"
echo "$r" | grep -q '"deleted":\[\]\|"deleted":0'; ok $? "delete outside /foreman/ did nothing"

r="$(curl -s "${H[@]}" -X POST -H 'Content-Type: application/json' -d "{\"paths\":[\"foreman/$FN\"]}" "$BASE/api/printers/$ID/storage/delete")"
echo "delete -> $r"
code="$(curl -s -o "$SCR/a1-after.json" -w '%{http_code}' "${H[@]}" "$BASE/api/printers/$ID/storage?path=foreman")"
[ "$code" = 200 ] && ! grep -q "\"name\":\"$FN\"" "$SCR/a1-after.json"; ok $? "gone from /foreman/ (listing HTTP $code)"

root_names | grep -v '"name":"foreman"' > "$SCR/a1-root-after.txt"
cmp -s "$SCR/a1-root-before.txt" "$SCR/a1-root-after.txt"; ok $? "rest of the SD root unchanged ($(wc -l < "$SCR/a1-root-after.txt") entries)"
rm -f "$SCR/$FN" "$SCR/a1-dl.txt"
exit $fail
