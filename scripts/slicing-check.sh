#!/usr/bin/env bash
# Slicing API end to end with the OrcaSlicer installed here (however it is installed):
# a scratch server (port 9193, own data dir, drivers and Spoolman off, so no printer
# is touched), two made-up printers (Bambu A1, Klipper), a box uploaded to the
# Library, then: status, presets, mapping, settings + override, slice with copies
# and a bed face, progress, G-code preview, save, cancel, discard, inspect, preset
# upload and the swatch direct path. Build first (cargo check-all or cargo build).
#   bash scripts/slicing-check.sh
set -u
ROOT="$(git rev-parse --show-toplevel)"
PORT=9193
BASE="http://127.0.0.1:$PORT"
RUN="$ROOT/.dev-logs/scratch/slicing-check-$(date +%Y%m%d-%H%M%S)"
BIN="$ROOT/target/debug/foreman-server"
mkdir -p "$RUN/data"
fails=0; server_pid=""
check() { if [[ "$2" == "$3" ]]; then printf 'PASS  %-26s %s\n' "$1" "$2"; else printf 'FAIL  %-26s got %s, want %s\n' "$1" "$2" "$3"; fails=$((fails + 1)); fi; }
ok() { if [[ "$2" == "true" ]]; then printf 'PASS  %-26s %s\n' "$1" "${3:-}"; else printf 'FAIL  %-26s %s\n' "$1" "${3:-}"; fails=$((fails + 1)); fi; }
trap '[[ -n "$server_pid" ]] && kill "$server_pid" 2>/dev/null' EXIT

# An ASCII STL box, w × d × h mm.
box() {
  local w=$1 d=$2 h=$3
  local v=("0 0 0" "$w 0 0" "$w $d 0" "0 $d 0" "0 0 $h" "$w 0 $h" "$w $d $h" "0 $d $h")
  local f=(0 2 1 0 3 2 4 5 6 4 6 7 0 1 5 0 5 4 1 2 6 1 6 5 2 3 7 2 7 6 3 0 4 3 4 7)
  echo "solid box"
  for ((i = 0; i < 36; i += 3)); do
    printf 'facet normal 0 0 0\nouter loop\nvertex %s\nvertex %s\nvertex %s\nendloop\nendfacet\n' \
      "${v[${f[i]}]}" "${v[${f[i+1]}]}" "${v[${f[i+2]}]}"
  done
  echo "endsolid box"
}

FOREMAN__DATA_DIR="$RUN/data" FOREMAN__PORT="$PORT" FOREMAN__HOST=127.0.0.1 \
  FOREMAN_CONFIG_FILE="$RUN/config.toml" FOREMAN__SPOOLMAN_ENABLED=false FOREMAN__DRIVERS_ENABLED=false \
  "$BIN" >"$RUN/server.log" 2>&1 &
server_pid=$!
for _ in $(seq 1 60); do curl -sf -m 1 "$BASE/api/health" >/dev/null && break; sleep 0.5; done

code="$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/server.log" | sed -n 's/.*Setup code: \([A-Z0-9-]*\).*/\1/p' | head -1)"
password="$(head -c 24 /dev/urandom | base64)"
token="$(curl -s -H 'Content-Type: application/json' "$BASE/api/auth/setup" \
  --data "{\"code\":\"$code\",\"username\":\"check\",\"password\":\"$password\",\"remember\":false,\"return_token\":true}" | jq -r '.token // empty')"
[[ -n "$token" ]] || { echo "FAIL  setup (see $RUN/server.log)"; exit 1; }
api() { curl -s -X "$1" -H "Authorization: Bearer $token" -H 'Content-Type: application/json' ${3:+--data "$3"} "$BASE$2"; }

# Orca is searched in the background at startup.
for _ in $(seq 1 120); do
  st="$(api GET /api/slicing/status)"
  [[ "$(jq -r .preset_count <<<"$st")" -gt 0 ]] 2>/dev/null && break
  [[ "$(jq -r .orca.reason <<<"$st")" != "not searched yet" && "$(jq -r .orca.found <<<"$st")" == false ]] && break
  sleep 0.5
done
echo "      status: $(jq -c '{found: .orca.found, version: .orca.version, how: .orca.how, profiles: .profiles_version, presets: .preset_count}' <<<"$st")"
check orca-found "$(jq -r .orca.found <<<"$st")" true
ok preset-list "$(api GET /api/slicing/presets | jq '[.[] | select(.name == "Bambu Lab A1 0.4 nozzle")] | length == 1')"

a1="$(api POST /api/printers '{"name":"A1 (made up)","firmware":"bambu","host":"192.0.2.21"}' | jq -r .id)"
kl="$(api POST /api/printers '{"name":"Klipper (made up)","firmware":"moonraker","host":"192.0.2.22"}' | jq -r .id)"
box 20 20 20 >"$RUN/cube.stl"
box 40 20 10 >"$RUN/bar.stl"
up() { curl -s -H "Authorization: Bearer $token" -F "file=@$1" "$BASE/api/library/upload?path=Models" | jq -r '.entries[0].id'; }
cube="$(up "$RUN/cube.stl")"; bar="$(up "$RUN/bar.stl")"

v="$(api GET "/api/slicing/printers/$kl")"
echo "      klipper suggestion: $(jq -c ".nozzles[0].suggestion" <<<"$v")"
check klipper-suggested "$(jq -r ".nozzles[] | select(.nozzle == 0.4) | .suggestion.machine_preset" <<<"$v")" "MyKlipper 0.4 nozzle"
check bad-preset-refused "$(api PUT "/api/slicing/printers/$a1" '{"machine_preset":"No Such Printer"}' | jq -r '.error != null')" true
v="$(api PUT "/api/slicing/printers/$a1" '{"machine_preset":"Bambu Lab A1 0.4 nozzle","nozzle":0.4,"default_process":"0.20mm Standard @BBL A1","allowed_processes":[],"swatch_process":"0.20mm Standard @BBL A1"}')"
check a1-mapping-saved "$(jq -r ".nozzles[] | select(.nozzle == 0.4) | .mapping.machine_preset" <<<"$v")" "Bambu Lab A1 0.4 nozzle"
check a1-nozzles-filled "$(jq -c "[.nozzles[] | select(.mapping != null) | .nozzle]" <<<"$v")" "[0.2,0.4,0.6,0.8]"
ok a1-processes "$(jq '.nozzles[] | select(.nozzle == 0.4) | .processes | index("0.16mm Optimal @BBL A1") != null' <<<"$v")"
api PUT "/api/slicing/printers/$kl" '{"machine_preset":"MyKlipper 0.4 nozzle","default_process":"0.20mm Standard @MyKlipper","allowed_processes":[]}' >/dev/null

s="$(api POST /api/slicing/settings "{\"printer_id\":$a1,\"overrides\":{\"layer_height\":0.16,\"sparse_infill_density\":\"25%\"}}")"
check settings-override "$(jq -r '.[] | select(.key == "layer_height") | .value' <<<"$s")" "0.16"
check settings-model "$(jq -r '.[] | select(.key == "printer_model") | .value' <<<"$s")" "Bambu Lab A1"
check unknown-key-refused "$(api POST /api/slicing/settings "{\"printer_id\":$a1,\"overrides\":{\"no_such\":1}}" | jq -r '.error != null')" true
ok schema "$(api GET /api/slicing/schema | jq '.settings | length > 500')"
ok inspect "$(api POST /api/slicing/inspect "{\"library_id\":$bar}" | jq '.objects | length == 1')"

wait_job() {
  local id=$1 j
  for _ in $(seq 1 240); do
    j="$(api GET "/api/slicing/jobs/$id")"
    case "$(jq -r .state <<<"$j")" in queued|slicing) sleep 0.5 ;; *) break ;; esac
  done
  echo "$j"
}

# A1: 3 cubes + a bar laid on its side (a baked bed face), one filament, an override.
j="$(api POST /api/slicing/jobs "{\"printer_id\":$a1,\"parts\":[{\"library_id\":$cube,\"copies\":3},{\"library_id\":$bar,\"ground\":{\"by\":\"normal\",\"normal\":[0,-1,0]}}],\"overrides\":{\"layer_height\":0.24}}")"
id="$(jq -r .id <<<"$j")"
check job-queued "$(jq -r .state <<<"$j")" queued
j="$(wait_job "$id")"
echo "      a1 job: $(jq -c '{state, error, plates: [.plates[] | {time_secs, weight_g, layer_count}], filaments, guessed, progress}' <<<"$j")"
check a1-slice-done "$(jq -r .state <<<"$j")" done
ok a1-one-plate "$(jq '.plates | length == 1' <<<"$j")"
ok a1-progress-seen "$(jq '.progress.percent >= 90' <<<"$j")"
check gcode-preview "$(api GET "/api/slicing/jobs/$id/gcode?plate=1" | grep -c '^; layer_height = 0.24')" 1
s="$(api POST "/api/slicing/jobs/$id/save" '{}')"
check a1-saved "$(jq -r .state <<<"$s")" saved
entry="$(jq -r .saved_entry_id <<<"$s")"
check saved-in-sliced "$(api GET "/api/library/files/$entry" | jq -r '.entry.path // .path')" "Sliced/cube.gcode.3mf"

# The same A1 with a 0.6 nozzle: its own presets; the saved file says 0.6 (Send's nozzle check reads it).
q="$(api GET "/api/slicing/printers/$a1/processes?nozzle=0.6")"
echo "      a1 0.6 qualities: $(jq -c '{machine, default_process, n: (.processes | length)}' <<<"$q")"
check a1-06-machine "$(jq -r .machine <<<"$q")" "Bambu Lab A1 0.6 nozzle"
check a1-06-default "$(jq -r .default_process <<<"$q")" "0.30mm Standard @BBL A1 0.6 nozzle"
j="$(api POST /api/slicing/jobs "{\"printer_id\":$a1,\"nozzle\":0.6,\"name\":\"cube 06\",\"parts\":[{\"library_id\":$cube}]}")"
j="$(wait_job "$(jq -r .id <<<"$j")")"
check a1-06-done "$(jq -r .state <<<"$j")" done
check a1-06-gcode-nozzle "$(api GET "/api/slicing/jobs/$(jq -r .id <<<"$j")/gcode?plate=1" | grep -m1 '^; nozzle_diameter = ' | tr -d '\r')" "; nozzle_diameter = 0.6"
s="$(api POST "/api/slicing/jobs/$(jq -r .id <<<"$j")/save" '{}')"
check a1-06-saved-nozzle "$(api GET "/api/library/files/$(jq -r .saved_entry_id <<<"$s")" | jq -r '.meta.nozzle_diameter // .entry.nozzle_diameter')" "0.6"

# Klipper: saved as G-code; then a cancelled job and a discarded one.
j="$(api POST /api/slicing/jobs "{\"printer_id\":$kl,\"parts\":[{\"library_id\":$cube}],\"filaments\":[{\"preset\":\"Generic PETG @System\"}],\"name\":\"klipper cube\"}")"
j="$(wait_job "$(jq -r .id <<<"$j")")"
check klipper-slice-done "$(jq -r .state <<<"$j")" done
s="$(api POST "/api/slicing/jobs/$(jq -r .id <<<"$j")/save")"
check klipper-saved-gcode "$(api GET "/api/library/files/$(jq -r .saved_entry_id <<<"$s")" | jq -r '.entry.name // .name')" "klipper cube.gcode"
j="$(api POST /api/slicing/jobs "{\"printer_id\":$kl,\"parts\":[{\"library_id\":$cube,\"copies\":40}]}")"
id="$(jq -r .id <<<"$j")"
sleep 1
api POST "/api/slicing/jobs/$id/cancel" >/dev/null
check cancelled "$(jq -r .state <<<"$(wait_job "$id")")" cancelled
check discard "$(api DELETE "/api/slicing/jobs/$id" | jq -r .state)" discarded
check discarded-gone "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "$BASE/api/slicing/jobs/$id")" 404

# A preset bundle upload, then the swatch direct path.
printf '{"name":"Check PLA","inherits":"Generic PLA @System","nozzle_temperature":["212"]}' >"$RUN/check.json"
check preset-upload "$(curl -s -H "Authorization: Bearer $token" --data-binary "@$RUN/check.json" "$BASE/api/slicing/presets/upload?name=check.json" | jq -r '.imported[0].name')" "Check PLA"
w="$(api POST /api/slicing/swatch "{\"printer_id\":$a1,\"filament\":{\"preset\":\"Check PLA\"},\"line1\":\"Check\",\"line2\":\"PLA\"}")"
echo "      swatch: $(jq -c '{state, error, name, plates: [.plates[] | {time_secs, weight_g}]}' <<<"$w")"
check swatch-saved "$(jq -r .state <<<"$w")" saved
check swatch-folder "$(api GET "/api/library/files/$(jq -r .saved_entry_id <<<"$w")" | jq -r '(.entry.path // .path) | split("/")[0:2] | join("/")')" "Sliced/Swatches"

grep -iE "panic|ERROR" "$RUN/server.log" | head -5
echo "logs in $RUN"
exit $((fails > 0))
