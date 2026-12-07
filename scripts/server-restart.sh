#!/usr/bin/env bash
# Stop this repo's Foreman server, rebuild it, start it in the background
# (log: .dev-logs/server.log) and wait until /api/health answers with the HEAD commit.
#   scripts/server-restart.sh            restart the server (desktop app keeps running)
#   scripts/server-restart.sh --stop     stop server, desktop app and vite
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source "$root/scripts/lib-nice.sh"
mkdir -p "$root/.dev-logs"
pats=("$root/target/debug/foreman-server")
[[ "${1:-}" == "--stop" ]] && pats+=("$root/target/debug/foreman-desktop" "$root/frontend/node_modules/.bin/vite" "tauri dev")
for pat in "${pats[@]}"; do
  pkill -f "$pat" 2>/dev/null || true
done
for _ in $(seq 1 20); do curl -sf -m 1 http://127.0.0.1:9090/api/health >/dev/null || break; sleep 0.5; done
[[ "${1:-}" == "--stop" ]] && { echo "stopped"; exit 0; }
"${NICE[@]}" cargo build -q -p foreman-server --manifest-path "$root/Cargo.toml" 2>&1 | grep -E "^error" || true
setsid "$root/target/debug/foreman-server" >"$root/.dev-logs/server.log" 2>&1 < /dev/null &
head="$(git -C "$root" rev-parse --short HEAD)"
for _ in $(seq 1 120); do
  h="$(curl -sf -m 1 http://127.0.0.1:9090/api/health || true)"
  [[ -n "$h" ]] && { echo "$h"; grep -q "$head" <<<"$h" && exit 0; echo "commit mismatch (HEAD $head)"; exit 1; }
  sleep 0.5
done
echo "server did not come up; see .dev-logs/server.log"; exit 1
