#!/usr/bin/env bash
# One-time copy of an existing Foreman data folder into /var/lib/foreman for the
# `foreman` service. Run with sudo, with Foreman (server and desktop app) quit:
#   sudo bash scripts/arch-migrate-data.sh [source-folder]
# Source defaults to ~/.local/share/foreman of the user who ran sudo.
# Never overwrites: it stops if /var/lib/foreman already holds a database.
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Run with sudo: sudo bash scripts/arch-migrate-data.sh" >&2
  exit 1
fi

DEST=/var/lib/foreman
USER_HOME="$(getent passwd "${SUDO_USER:-root}" | cut -d: -f6)"
SRC="${1:-$USER_HOME/.local/share/foreman}"

if [ ! -f "$SRC/foreman.db" ]; then
  echo "No foreman.db in $SRC; pass the data folder as an argument." >&2
  exit 1
fi
if [ -e "$DEST/foreman.db" ]; then
  echo "$DEST/foreman.db already exists; not touching it. Move it away first if you really want to replace it." >&2
  exit 1
fi
if systemctl is-active --quiet foreman; then
  echo "The foreman service is running; stop it first: sudo systemctl stop foreman" >&2
  exit 1
fi
if command -v ss >/dev/null 2>&1 && ss -ltn 'sport = :9090' | grep -q LISTEN; then
  echo "Something still listens on port 9090 (the old Foreman server?). Quit it first." >&2
  exit 1
fi
if ! getent passwd foreman >/dev/null; then
  systemd-sysusers /usr/lib/sysusers.d/foreman.conf
fi

mkdir -p "$DEST"
# SQLite keeps recent writes in the -wal file, so the whole folder is copied.
cp -a "$SRC"/. "$DEST"/
chown -R foreman:foreman "$DEST"
chmod 0750 "$DEST"
echo "Copied $SRC -> $DEST ($(du -sh "$DEST" | cut -f1))."
echo "Next: sudo systemctl enable --now foreman"
