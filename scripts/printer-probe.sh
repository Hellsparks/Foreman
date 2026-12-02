#!/usr/bin/env bash
# Read-only probe of every printer through the local dev server:
# list, capabilities (webcams), snapshot status/type/size, printer file list.
#   bash scripts/printer-probe.sh
# Starts target/debug/foreman-server if nothing answers on :9090 and leaves it running
# (stop it with: pkill -f target/debug/foreman-server).
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
bin="$root/target/debug/foreman-server"
mkdir -p "$root/.dev-logs/scratch"
if ! curl -sf "$base/api/health" >/dev/null; then
  nohup "$bin" >"$root/.dev-logs/server.log" 2>&1 &
  for _ in $(seq 1 60); do curl -sf "$base/api/health" >/dev/null && break; sleep 0.5; done
fi
echo "health: $(curl -s "$base/api/health")"
token="$("$bin" dev-token 2>/dev/null)"
auth=(-H "Authorization: Bearer $token")
sleep "${PROBE_WAIT:-8}" # let drivers connect
list="$(curl -s "${auth[@]}" "$base/api/printers")"
echo "$list" | python3 -c '
import json,sys
for p in json.load(sys.stdin):
    print(p["id"], p["name"], p["firmware"], "reach=", p.get("reach"), "state=", (p.get("status") or {}).get("state"), "controls=", json.dumps(p.get("controls")))'
for id in $(echo "$list" | python3 -c 'import json,sys; print(" ".join(str(p["id"]) for p in json.load(sys.stdin)))'); do
  echo "== printer $id"
  echo "caps.webcams: $(curl -s "${auth[@]}" "$base/api/printers/$id/capabilities" | python3 -c 'import json,sys; c=json.load(sys.stdin); print(json.dumps(c.get("webcams")), "camera_type=", c.get("camera_type"))' 2>&1)"
  curl -s "${auth[@]}" -o "$root/.dev-logs/scratch/snap-$id.bin" -w "snapshot: %{http_code} %{content_type} %{size_download} bytes in %{time_total}s\n" "$base/api/printers/$id/snapshot"
  curl -s "${auth[@]}" -o "$root/.dev-logs/scratch/files-$id.json" -w "files/roots: %{http_code} %{size_download} bytes in %{time_total}s\n" --max-time 40 "$base/api/printers/$id/files/roots"
  head -c 300 "$root/.dev-logs/scratch/files-$id.json"; echo
done
