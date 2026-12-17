#!/usr/bin/env bash
# Runs after every job on the foreman-local runner (ACTIONS_RUNNER_HOOK_JOB_COMPLETED).
# Keeps the runner folder from growing without end:
#   - the shared cargo target dir is wiped once it passes TARGET_CAP_GB (next run is cold once);
#   - runner diagnostics and temp files older than 14 days are deleted.
# Never fails the job: every step is best-effort.
set -uo pipefail

RUNNER_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_CAP_GB="${FOREMAN_CI_TARGET_CAP_GB:-30}"
target="${CARGO_TARGET_DIR:-$RUNNER_ROOT/cache/target}"

if [[ -d "$target" ]]; then
  size_gb=$(du -s --block-size=1G "$target" 2>/dev/null | cut -f1)
  if [[ -n "$size_gb" && "$size_gb" -gt "$TARGET_CAP_GB" ]]; then
    echo "foreman-local runner: cargo target is ${size_gb} GB (cap ${TARGET_CAP_GB} GB), wiping it"
    rm -rf -- "$target"
  else
    echo "foreman-local runner: cargo target is ${size_gb:-0} GB (cap ${TARGET_CAP_GB} GB)"
  fi
fi

find "$RUNNER_ROOT/_diag" -type f -mtime +14 -delete 2>/dev/null
find "$RUNNER_ROOT/_work/_temp" -mindepth 1 -mtime +14 -delete 2>/dev/null
exit 0
