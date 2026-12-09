#!/usr/bin/env bash
# Harden a local fast batch: merge it into a harden branch and run the full gate.
#
# Run from the main worktree. The fast branch stays local; this script creates
# `harden/<batch>` from origin/main, merges the fast commits (preserved, not
# squashed), and runs scripts/check.sh. On success it prints the push/PR
# commands (or runs them with --push). After the PR merges, reset the fast
# worktree with --reset-fast.
#
# Usage:
#   scripts/harden.sh [--batch NAME] [--push]
#   scripts/harden.sh --reset-fast
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

batch=""
push=0
reset_fast=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --batch) batch="${2:-}"; shift 2 ;;
    --push) push=1; shift ;;
    --reset-fast) reset_fast=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "harden.sh: unknown argument $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ "$(git rev-parse --abbrev-ref HEAD)" != "main" ]; then
  echo "harden.sh: run from the main worktree (branch main)" >&2
  exit 2
fi

main_root=$(git worktree list --porcelain | sed -n 's/^worktree //p' | head -1)

fast_worktree() {
  git worktree list --porcelain | awk '
    /^worktree / { path = $0; sub(/^worktree /, "", path) }
    /^branch refs\/heads\/fast$/ { print path; exit }
  '
}

fast_path=$(fast_worktree)
if [ -n "$fast_path" ] && [ -n "$(git -C "$fast_path" status --porcelain)" ]; then
  echo "harden.sh: the fast worktree has uncommitted changes; commit them first" >&2
  exit 1
fi

if [ "$reset_fast" -eq 1 ]; then
  if [ -z "$fast_path" ]; then
    echo "harden.sh: no worktree checks out the fast branch" >&2
    exit 1
  fi
  if [ -n "$(git -C "$fast_path" status --porcelain)" ]; then
    echo "harden.sh --reset-fast: fast has uncommitted changes; commit or discard them" >&2
    exit 1
  fi
  git -C "$fast_path" reset --hard main
  echo "fast reset to $(git rev-parse --short main)"
  exit 0
fi

if [ -z "$batch" ]; then
  batch=$(date +%Y%m%d-%H%M)
fi
case "$batch" in
  *[!A-Za-z0-9._-]*) echo "harden.sh: batch may only use letters, digits, . _ -" >&2; exit 2 ;;
esac

base=main
if git rev-parse --verify --quiet origin/main >/dev/null; then
  if [ "$(git rev-parse main)" != "$(git rev-parse origin/main)" ]; then
    echo "harden.sh: main is not at origin/main; push or sync the validated work first" >&2
    exit 1
  fi
  base=origin/main
fi

ahead=$(git rev-list --count "$base..fast")
if [ "$ahead" -eq 0 ]; then
  echo "harden.sh: fast has no commits beyond main; nothing to harden"
  exit 0
fi

path="$main_root/.worktrees/harden-$batch"
if [ -e "$path" ]; then
  echo "harden.sh: $path already exists" >&2
  exit 1
fi

git worktree add "$path" -b "harden/$batch" "$base"

if ! git -C "$path" merge --no-ff fast -m "harden: merge fast ($ahead commits)"; then
  echo "harden.sh: merge conflict; resolve it in $path, then run:" >&2
  echo "  cd $path && ./scripts/check.sh" >&2
  exit 1
fi

if ! (cd "$path" && ./scripts/check.sh); then
  echo "harden.sh: the full gate failed; fix in $path, then run:" >&2
  echo "  cd $path && ./scripts/check.sh" >&2
  exit 1
fi

fast_tip=$(git -C "$path" rev-parse --short fast)
echo "validated $ahead fast commit(s) at $fast_tip"
echo "  branch: harden/$batch"
echo "  push:   git -C $path push -u origin harden/$batch"
echo "  pr:     gh pr create --base main --head harden/$batch --title \"harden: $batch\" --body \"Validated-Fast-Tip: $fast_tip\""
echo "after the PR merges: scripts/harden.sh --reset-fast"

if [ "$push" -eq 1 ]; then
  if ! command -v gh >/dev/null; then
    echo "harden.sh: gh is not installed; push the branch and open the PR manually" >&2
    exit 1
  fi
  git -C "$path" push -u origin "harden/$batch"
  gh pr create --base main --head "harden/$batch" \
    --title "harden: $batch" \
    --body "Validated-Fast-Tip: $fast_tip"
fi
