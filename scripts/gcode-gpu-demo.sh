#!/usr/bin/env bash
# Builds the gcode-gpu demo (page + server), then serves it or checks it headless.
#   bash scripts/gcode-gpu-demo.sh serve [--lan]    http://127.0.0.1:9300 until Ctrl-C (--lan: all interfaces)
#   bash scripts/gcode-gpu-demo.sh check FILE...    headless timings + screenshots
#   bash scripts/gcode-gpu-demo.sh bench FILE...    parse timings only, no browser
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
source "$ROOT/scripts/lib-nice.sh"
export CARGO_TARGET_DIR="$ROOT/target/gcode-gpu"
mode="${1:-serve}"
shift || true

"${NICE[@]}" cargo build -q --release --features demo --manifest-path "$ROOT/crates/gcode-gpu/Cargo.toml"
if [ "$mode" = bench ]; then
  exec "$CARGO_TARGET_DIR/release/gcode-gpu-demo" --bench "$@"
fi
"${NICE[@]}" "$ROOT/frontend/node_modules/.bin/vite" build "$ROOT/crates/gcode-gpu/demo" --logLevel warn
case "$mode" in
  serve) exec "$CARGO_TARGET_DIR/release/gcode-gpu-demo" "$@" ;;
  check) exec node "$ROOT/scripts/gcode-gpu-check.cjs" "$@" ;;
  *) echo "usage: $0 serve|check|bench [FILE...]" >&2; exit 2 ;;
esac
