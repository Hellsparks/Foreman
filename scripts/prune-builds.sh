#!/usr/bin/env bash
# Keep build output capped: only the newest N builds of everything (default 5).
#   bash scripts/prune-builds.sh              (works from fish)
#   bash scripts/prune-builds.sh --keep 3
#   bash scripts/prune-builds.sh --dry-run    (say what would go, delete nothing)
# FOREMAN_KEEP_BUILDS=N sets the default. Run by update-arch.sh and dev-check.sh.
#
# What it prunes:
#  - cargo target dirs of this checkout and of its git worktrees: inside each
#    profile (debug, release, <triple>/<profile>) every crate keeps its N newest
#    variants in deps/, .fingerprint/, build/ and incremental/ (cargo never deletes
#    the old hashes itself, so each code or feature change leaves one behind);
#  - whole target dirs of worktrees whose branch is already merged into
#    origin/main, and of worktrees beyond the N most recently built
#    (this checkout's own target is never removed);
#  - the Arch package cache (~/.cache/foreman-arch-build): N newest packages,
#    and the same per-crate pruning in makepkg's cargo target.
# A profile that cargo is building right now (its .cargo-lock is held) is skipped,
# and the lock is held while pruning so no build starts meanwhile. Never touches
# source, user data or anything outside target dirs and the package cache.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KEEP="${FOREMAN_KEEP_BUILDS:-5}"
DRY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP="$2"; shift 2 ;;
    --dry-run) DRY=1; shift ;;
    *) echo "usage: prune-builds.sh [--keep N] [--dry-run]" >&2; exit 2 ;;
  esac
done
case "$KEEP" in ''|*[!0-9]*|0) echo "--keep must be a number >= 1" >&2; exit 2 ;; esac

IONICE=()
if command -v ionice >/dev/null 2>&1; then IONICE=(ionice -c3); fi
HAVE_FLOCK=0
if command -v flock >/dev/null 2>&1; then HAVE_FLOCK=1; fi

FREED=0
human() { awk -v b="$1" 'BEGIN { split("B KB MB GB TB", u); i = 1; while (b >= 1024 && i < 5) { b /= 1024; i++ } printf "%.1f %s", b, u[i] }'; }

# remove <dir> <names...>: delete those entries of <dir>, counting their size.
# (xargs, since deps/ can list thousands of names.)
remove() {
  local dir="$1"; shift
  [ $# -gt 0 ] || return 0
  local bytes
  bytes="$(printf '%s\0' "$@" | (cd "$dir" && xargs -0 du -sb -- 2>/dev/null) | awk '{s += $1} END {print s + 0}')"
  FREED=$((FREED + bytes))
  if [ $DRY -eq 0 ]; then
    printf '%s\0' "$@" | (cd "$dir" && xargs -0 "${IONICE[@]}" rm -rf --)
  fi
}

# Entries of <dir> named <stem>-<hash>[.ext] that are not among their stem's
# KEEP newest hashes (a hash's age is its newest file).
stale_entries() {
  find "$1" -mindepth 1 -maxdepth 1 -printf '%T@\t%f\n' 2>/dev/null | awk -F'\t' -v keep="$KEEP" '
    {
      base = $2; sub(/\..*$/, "", base)
      i = match(base, /-[0-9a-z]+$/)
      if (!i) next
      hash = substr(base, i + 1); stem = substr(base, 1, i - 1)
      # deps/build/.fingerprint use 16 hex digits, incremental/ 13 base-36 ones.
      if (length(hash) != 16 && length(hash) != 13) next
      key = stem SUBSEP hash
      if (!(key in mt)) { nk[stem]++; keys[stem, nk[stem]] = key }
      if ($1 > mt[key]) mt[key] = $1
      files[key] = files[key] $2 "\n"
    }
    END {
      for (stem in nk) {
        if (nk[stem] <= keep) continue
        for (a = 1; a <= nk[stem]; a++) {
          k = keys[stem, a]; newer = 0
          for (b = 1; b <= nk[stem]; b++) if (mt[keys[stem, b]] > mt[k]) newer++
          if (newer >= keep) printf "%s", files[k]
        }
      }
    }'
}

prune_profile() {
  local prof="$1" sub
  for sub in deps .fingerprint build incremental; do
    [ -d "$prof/$sub" ] || continue
    local list=()
    mapfile -t list < <(stale_entries "$prof/$sub")
    remove "$prof/$sub" "${list[@]}"
  done
}

# Prune one profile dir under its cargo lock; skip it while a build holds the lock.
prune_profile_locked() {
  local prof="$1"
  if [ $HAVE_FLOCK -eq 1 ] && [ -e "$prof/.cargo-lock" ]; then
    if ! (
      exec 9<"$prof/.cargo-lock"
      flock -n 9 || exit 75
      prune_profile "$prof"
      echo "$FREED" >"$prof/.prune-freed"
    ); then
      echo "  skip $prof (cargo is building there)"
      return 0
    fi
    FREED="$(cat "$prof/.prune-freed")"; rm -f "$prof/.prune-freed"
  else
    prune_profile "$prof"
  fi
}

target_busy() {
  [ $HAVE_FLOCK -eq 1 ] || return 1
  local lock
  while IFS= read -r lock; do
    flock -n "$lock" true || return 0
  done < <(find "$1" -maxdepth 3 -name .cargo-lock 2>/dev/null)
  return 1
}

# Newest .cargo-lock (touched on every build) in a target dir, as epoch seconds.
last_build() {
  find "$1" -maxdepth 3 -name .cargo-lock -printf '%T@\n' 2>/dev/null | sort -rn | head -n 1 | cut -d. -f1
}

[ $DRY -eq 1 ] && echo "prune-builds: dry run, nothing is deleted"
echo "prune-builds: keeping the $KEEP newest builds"

# --- target dirs: this checkout + its worktrees -------------------------------
TARGETS=()
while IFS= read -r wt; do
  [ -d "$wt/target" ] && TARGETS+=("$wt/target")
done < <(git -C "$ROOT" worktree list --porcelain | awk '/^worktree /{ sub(/^worktree /, ""); print }')

OWN="$ROOT/target"

# Worktrees whose HEAD is already in origin/main (merged work) and that nothing
# built in the last day: their target goes. (The day spares a fresh worktree that
# starts at main and has no commit of its own yet.) Uses the last fetched
# origin/main; no network.
DAY_AGO=$(( $(date +%s) - 86400 ))
if git -C "$ROOT" rev-parse -q --verify origin/main >/dev/null; then
  LEFT=()
  for t in "${TARGETS[@]}"; do
    wt="$(dirname "$t")"
    head="$(git -C "$wt" rev-parse -q --verify HEAD 2>/dev/null || true)"
    lb="$(last_build "$t")"
    if [ "$t" != "$OWN" ] && [ -n "$head" ] && [ "${lb:-0}" -lt "$DAY_AGO" ] \
      && git -C "$ROOT" merge-base --is-ancestor "$head" origin/main 2>/dev/null; then
      if target_busy "$t"; then
        echo "  skip $t (cargo is building there)"
        LEFT+=("$t")
        continue
      fi
      before=$FREED
      remove "$wt" target
      echo "  removed $t ($(human $((FREED - before))), branch already merged)"
    else
      LEFT+=("$t")
    fi
  done
  TARGETS=("${LEFT[@]}")
fi

# Worktree targets beyond the KEEP most recently built go entirely.
mapfile -t ORDERED < <(for t in "${TARGETS[@]}"; do lb="$(last_build "$t")"; printf '%s\t%s\n' "${lb:-0}" "$t"; done | sort -rn | cut -f2)
rank=0
KEPT=()
for t in "${ORDERED[@]}"; do
  rank=$((rank + 1))
  if [ "$t" != "$OWN" ] && [ $rank -gt "$KEEP" ]; then
    if target_busy "$t"; then
      echo "  skip $t (cargo is building there)"
      KEPT+=("$t")
      continue
    fi
    before=$FREED
    remove "$(dirname "$t")" target
    echo "  removed $t ($(human $((FREED - before))), an older worktree build)"
  else
    KEPT+=("$t")
  fi
done

for t in "${KEPT[@]}"; do
  before=$FREED
  while IFS= read -r lock; do
    prune_profile_locked "$(dirname "$lock")"
  done < <(find "$t" -maxdepth 3 -name .cargo-lock 2>/dev/null)
  echo "  pruned $t ($(human $((FREED - before))))"
done

# --- Arch package cache --------------------------------------------------------
WORK="${XDG_CACHE_HOME:-$HOME/.cache}/foreman-arch-build"
if [ -d "$WORK" ]; then
  before=$FREED
  mapfile -t OLD < <(cd "$WORK" && ls -1t -- foreman-git-*.pkg.tar.zst 2>/dev/null | tail -n +$((KEEP + 1)))
  remove "$WORK" "${OLD[@]}"
  # makepkg's own cargo target (release build of the package).
  while IFS= read -r lock; do
    prune_profile_locked "$(dirname "$lock")"
  done < <(find "$WORK/src" -maxdepth 4 -path '*/target/*' -name .cargo-lock 2>/dev/null)
  echo "  pruned $WORK ($(human $((FREED - before))))"
fi

if [ $DRY -eq 1 ]; then
  echo "prune-builds: would free $(human "$FREED")"
else
  echo "prune-builds: freed $(human "$FREED")"
fi
