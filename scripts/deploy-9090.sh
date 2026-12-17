#!/usr/bin/env bash
# Puts this checkout's release server and built UI into the owner's user-service Foreman
# (~/.local/opt/foreman/usr), restarts foreman.service and waits for /api/health.
# Build first: release foreman-server and `npm --prefix frontend run build`.
# Back up ~/.local/share/foreman before a build that adds a migration.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
opt="$HOME/.local/opt/foreman/usr"
[ -x "$root/target/release/foreman-server" ] || { echo "no release build"; exit 1; }
[ -f "$root/frontend/dist/index.html" ] || { echo "no frontend build"; exit 1; }
cp "$root/target/release/foreman-server" "$opt/bin/foreman-server.new"
mv "$opt/bin/foreman-server.new" "$opt/bin/foreman-server"
rsync -a --delete "$root/frontend/dist/" "$opt/share/foreman/frontend/"
systemctl --user restart foreman.service
for _ in $(seq 1 60); do
  if h="$(curl -sf -m 1 http://127.0.0.1:9090/api/health)"; then
    echo "9090 running $(echo "$h" | jq -r .commit | cut -c1-7) (checkout $(git -C "$root" rev-parse --short HEAD))"
    exit 0
  fi
  sleep 0.5
done
echo "FAIL  9090 did not come up"; journalctl --user -u foreman.service -n 20 --no-pager; exit 1
