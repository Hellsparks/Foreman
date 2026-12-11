#!/usr/bin/env bash
# Install the repo's git hooks: point git at scripts/hooks (in the repo, versioned).
# Same thing by hand, in fish or on Windows:  git config core.hooksPath scripts/hooks
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
chmod +x "$root/scripts/hooks/"*
git -C "$root" config core.hooksPath scripts/hooks
echo "hooks installed: $(git -C "$root" config core.hooksPath)"
