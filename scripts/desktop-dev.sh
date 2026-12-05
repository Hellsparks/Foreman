#!/usr/bin/env bash
# Desktop dev app (Tauri 2): stops this repo's desktop app/vite (the server keeps
# running; start it with scripts/server-restart.sh), then runs
# `tauri dev` from crates/foreman-desktop (it starts vite itself).
# Output: .dev-logs/desktop.log. Run it in the background; stop with
# scripts/server-restart.sh --stop.
#
# Windows: from crates\foreman-desktop run ..\..\frontend\node_modules\.bin\tauri dev
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/.dev-logs"
for pat in "$ROOT/target/debug/foreman-desktop" "$ROOT/frontend/node_modules/.bin/vite" "tauri dev"; do
  pkill -f "$pat" 2>/dev/null || true
done
cd "$ROOT/crates/foreman-desktop" || exit 1
# WebKit's remote inspector on 127.0.0.1:9222 lets scripts/desk-eval.cjs run JS in
# the app's webviews (no pointer automation needed).
WEBKIT_INSPECTOR_HTTP_SERVER="${WEBKIT_INSPECTOR_HTTP_SERVER:-127.0.0.1:9222}" \
  exec "$ROOT/frontend/node_modules/.bin/tauri" dev >"$ROOT/.dev-logs/desktop.log" 2>&1
