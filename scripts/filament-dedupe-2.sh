#!/usr/bin/env bash
# Filament dedupe, part 2 (the 14 filaments with the modifier baked into material/name).
#
#   scripts/filament-dedupe-2.sh dry-run|test-copy|apply [spoolman.db] [--approve ID,ID]
#
# dry-run:   snapshots the DB into .dev-logs/scratch/dedupe2/ and prints the plan from the
#            snapshot (read-only). Nothing is written to the source DB.
# test-copy: applies the plan to a snapshot copy in .dev-logs/scratch/dedupe2/ and checks it.
# apply:     the real DB. Refuses while foreman-server/-desktop runs; takes a timestamped
#            backup to ~/foreman-backups/spoolman-pre-dedupe2-<ts>/ first, then applies in
#            one transaction (rolled back on any failed check).
# Default DB: ~/.local/share/spoolman/spoolman.db. --approve: flagged ids to include.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
sqldir="$root/scripts/filament-dedupe-2"
scratch="$root/.dev-logs/scratch/dedupe2"

mode="${1:-}"
shift || true
db="$HOME/.local/share/spoolman/spoolman.db"
approve=""
while [ $# -gt 0 ]; do
  case "$1" in
    --approve) approve="$2"; shift 2 ;;
    *) db="$1"; shift ;;
  esac
done
[ -f "$db" ] || { echo "no database at $db" >&2; exit 1; }

approve_sql() {
  local ids="${approve//[^0-9,]/}"
  [ -z "$ids" ] && return 0
  local IFS=,
  for id in $ids; do echo "INSERT INTO approve_flagged VALUES ($id);"; done
}

case "$mode" in
  dry-run)
    mkdir -p "$scratch"
    snap="$scratch/dry-run-snapshot.db"
    rm -f "$snap"
    sqlite3 "file:$db?mode=ro" ".backup '$snap'"
    echo "source: $db (snapshot: $snap)"
    { cat "$sqldir/plan.sql"; approve_sql; cat "$sqldir/report.sql"; } \
      | sqlite3 -bail -readonly "$snap"
    ;;
  test-copy)
    # Apply to a snapshot copy, then re-run the plan on the result (must find nothing).
    mkdir -p "$scratch"
    copy="$scratch/test-copy.db"
    rm -f "$copy" "$copy-wal" "$copy-shm"
    sqlite3 "file:$db?mode=ro" ".backup '$copy'"
    echo "source: $db (copy: $copy)"
    { cat "$sqldir/plan.sql"; approve_sql; cat "$sqldir/apply.sql"; } | sqlite3 -bail "$copy"
    echo
    echo "=== Re-run on the result (expect no merges, filaments_now = filaments_after)"
    { cat "$sqldir/plan.sql"; approve_sql
      echo "SELECT count(*) AS merges_left FROM merge_map;"
      echo "SELECT count(*) AS plan_rows_left FROM filament f JOIN active_plan p ON p.id = f.id WHERE f.material != p.new_material OR f.name != p.new_name;"
      echo "PRAGMA integrity_check;"; } | sqlite3 -bail -readonly "$copy"
    ;;
  apply)
    # Real DB: refuse while a server holds it, back up, verify the backup, then apply.
    if pgrep -x foreman-server >/dev/null || pgrep -x foreman-desktop >/dev/null; then
      echo "stop foreman-server / foreman-desktop first (they own the Spoolman DB)" >&2
      exit 1
    fi
    ts="$(date +%Y%m%dT%H%M%S)"
    bdir="$HOME/foreman-backups/spoolman-pre-dedupe2-$ts"
    mkdir -p "$bdir"
    sqlite3 "file:$db?mode=ro" ".backup '$bdir/spoolman.db'"
    check="$(sqlite3 -readonly "$bdir/spoolman.db" 'PRAGMA integrity_check;')"
    [ "$check" = "ok" ] || { echo "backup check failed: $check" >&2; exit 1; }
    echo "backup: $bdir/spoolman.db (integrity $check," \
      "$(sqlite3 -readonly "$bdir/spoolman.db" 'SELECT count(*) FROM filament') filaments)"
    { cat "$sqldir/plan.sql"; approve_sql; cat "$sqldir/apply.sql"; } | sqlite3 -bail "$db"
    echo "integrity after: $(sqlite3 -readonly "$db" 'PRAGMA integrity_check;')"
    ;;
  *)
    echo "usage: $0 dry-run|test-copy|apply [spoolman.db] [--approve ID,ID]" >&2
    exit 2
    ;;
esac
