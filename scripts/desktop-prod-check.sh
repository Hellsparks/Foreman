#!/usr/bin/env bash
# Build the desktop app the way a release serves its pages (bundled frontend on
# tauri://, no dev server) without installers, into target/prod-check so the dev
# build is untouched. Then run it with the WebKit remote inspector on :9223.
#   bash scripts/desktop-prod-check.sh build    -> .dev-logs/prod-check-build.log
#   bash scripts/desktop-prod-check.sh run      (background; stop with: pkill -f target/prod-check)
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$ROOT/.dev-logs"
case "${1:-}" in
  build)
    cd "$ROOT/crates/foreman-desktop" || exit 1
    CARGO_TARGET_DIR="$ROOT/target/prod-check" \
      "$ROOT/frontend/node_modules/.bin/tauri" build --debug --no-bundle >"$ROOT/.dev-logs/prod-check-build.log" 2>&1
    rc=$?
    grep -E "^error|Finished|Built application" "$ROOT/.dev-logs/prod-check-build.log" | sed 's/\x1b\[[0-9;]*m//g'
    exit $rc ;;
  run)
    WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:9223 \
      exec "$ROOT/target/prod-check/debug/foreman-desktop" >"$ROOT/.dev-logs/prod-check-run.log" 2>&1 ;;
  *) sed -n 2,7p "$0"; exit 2 ;;
esac
