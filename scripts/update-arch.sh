#!/usr/bin/env bash
# Update the installed Foreman package (Arch): pull, build the package from this
# checkout, install it with pacman, restart the `foreman` service.
#   bash scripts/update-arch.sh            (works from fish)
#   bash scripts/update-arch.sh --no-pull  (build what is checked out)
# Needs sudo for the install and the restart. The build runs niced.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib-nice.sh
source "$ROOT/scripts/lib-nice.sh"

if [ "${1:-}" != "--no-pull" ]; then
  git -C "$ROOT" pull --ff-only
fi

BRANCH="$(git -C "$ROOT" rev-parse --abbrev-ref HEAD)"
export FOREMAN_GIT_URL="file://$ROOT"
export FOREMAN_GIT_BRANCH="$BRANCH"
echo "==> Building foreman-git from $ROOT ($BRANCH @ $(git -C "$ROOT" rev-parse --short HEAD))"

# makepkg refuses to run as root and keeps its work folder out of the checkout.
WORK="${XDG_CACHE_HOME:-$HOME/.cache}/foreman-arch-build"
mkdir -p "$WORK"
cp "$ROOT/packaging/arch/PKGBUILD" "$ROOT/packaging/arch/foreman.install" "$WORK/"
# The package files come from the checked-out source, but the PKGBUILD copy above
# is read from the working tree, so both stay in step.
(
  cd "$WORK"
  "${NICE[@]}" makepkg -sf --noconfirm
)

PKG="$(ls -t "$WORK"/foreman-git-*.pkg.tar.zst | head -n 1)"
echo "==> Installing $PKG"
sudo pacman -U --noconfirm "$PKG"

if systemctl is-enabled --quiet foreman 2>/dev/null; then
  echo "==> Restarting the foreman service"
  sudo systemctl restart foreman
  systemctl --no-pager --lines=0 status foreman || true
else
  echo "==> The foreman service is not enabled yet: sudo systemctl enable --now foreman"
fi

# Keep build output capped at the 5 newest builds (packages, cargo targets).
bash "$ROOT/scripts/prune-builds.sh" || echo "==> prune-builds failed (the install itself is done)"
