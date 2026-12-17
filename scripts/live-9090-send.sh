#!/usr/bin/env bash
# The Send card of Library file <id> on the owner's running Foreman, headless.
#   bash scripts/live-9090-send.sh <id> [--no-spool P1,P2] [--reslice <printer>]
# --no-spool: those rows must ask for the swatch's spool, without "Print without a spool".
# --reslice: press "Re-slice for <printer>", slice, save to the Library (never prints),
#   then print the new file's name, format and picture.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
base="${FOREMAN_URL:-http://127.0.0.1:9090}"
data="${FOREMAN__DATA_DIR:-$HOME/.local/share/foreman}"
file="$1"; shift
nospool=""; reslice=""
while [ $# -gt 0 ]; do
  case "$1" in
    --no-spool) nospool="$2"; shift 2 ;;
    --reslice) reslice="$2"; shift 2 ;;
    *) echo "unknown $1"; exit 2 ;;
  esac
done
out="$root/.dev-logs/live-9090"
mkdir -p "$out"
token="$(FOREMAN__DATA_DIR="$data" "$root/target/debug/foreman-server" dev-token 2>/dev/null)"
before="$(sqlite3 -readonly "$data/foreman.db" "select coalesce(max(id),0) from library_entry")"
BASE="$base" TOKEN="$token" OUT="$out" FILE="$file" RESLICE="$reslice" NOSPOOL="$nospool" \
  nice -n 19 node "$root/scripts/live-9090-send.cjs" || status=$?
if [ -n "$reslice" ]; then
  sqlite3 -readonly "$data/foreman.db" \
    "select e.id, e.path, m.format, coalesce(m.thumb_file,'') from library_entry e left join file_meta m on m.entry_id = e.id where e.id > $before and e.kind = 'file'" |
    while IFS='|' read -r id p fmt thumb; do
      echo "new file: #$id $p  format=$fmt  picture=${thumb:-none}"
      [ -n "$thumb" ] && cp "$data/library-cache/thumbs/$thumb" "$out/reslice-new-thumb.png"
    done
fi
exit "${status:-0}"
