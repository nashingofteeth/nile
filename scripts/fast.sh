#!/usr/bin/env bash
# Fast local iteration: build, install and commit on the local `fast` branch.
#
# This lane is deliberately local-only: it skips `scripts/check.sh` and CI.
# Nothing leaves the machine until `scripts/harden.sh` has merged the batch
# and the full gate has passed on a `harden/*` branch.
#
# Usage:
#   scripts/fast.sh --init                      # create .worktrees/fast
#   scripts/fast.sh [--debug] [--no-install] "message"
#
# The default build is release (the binary you actually run) and installs
# `nile` + the `nle` symlink into $CARGO_HOME/bin. `--debug` keeps the loop
# faster; `--no-install` just builds.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
}

init=0
release=1
install=1
message=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --init) init=1; shift ;;
    --debug) release=0; shift ;;
    --release) release=1; shift ;;
    --no-install) install=0; shift ;;
    -h|--help) usage; exit 0 ;;
    --) shift; break ;;
    -*) echo "fast.sh: unknown option $1" >&2; usage >&2; exit 2 ;;
    *) break ;;
  esac
done
if [ "$#" -gt 0 ]; then
  message="$*"
fi

if [ "$init" -eq 1 ]; then
  branch=$(git rev-parse --abbrev-ref HEAD)
  if [ "$branch" != "main" ]; then
    echo "fast.sh --init: run this from main (currently $branch)" >&2
    exit 2
  fi
  if [ ! -d .worktrees/fast ]; then
    if git show-ref --verify --quiet refs/heads/fast; then
      git worktree add .worktrees/fast fast
    else
      git worktree add .worktrees/fast -b fast main
    fi
  fi
  git config core.hooksPath .githooks
  echo "fast worktree ready: $(pwd)/.worktrees/fast"
  echo "next: cd .worktrees/fast && scripts/fast.sh --release \"message\""
  exit 0
fi

branch=$(git rev-parse --abbrev-ref HEAD)
if [ "$branch" != "fast" ]; then
  echo "fast.sh: run from the fast worktree (branch fast); use --init first" >&2
  exit 2
fi
if [ -n "$(git status --porcelain)" ] && [ -z "$message" ]; then
  message="wip: fast edit"
fi

cargo fmt --all

if [ "$release" -eq 1 ]; then
  cargo build -p nile --release
  binary=target/release/nile
else
  cargo build -p nile
  binary=target/debug/nile
fi

if [ "$install" -eq 1 ]; then
  bin_dir="${CARGO_HOME:-$HOME/.cargo}/bin"
  mkdir -p "$bin_dir"
  install -m 755 "$binary" "$bin_dir/nile"
  ln -sf nile "$bin_dir/nle"
  echo "installed $bin_dir/nile"
fi

if [ -n "$(git status --porcelain)" ]; then
  git add -A
  git commit -m "$message" -m "Fast-Lane: true"
  echo "committed $(git rev-parse --short HEAD)"
else
  echo "no changes to commit"
fi

if [ "$(git config --get core.hooksPath || true)" != ".githooks" ]; then
  echo "hint: git config core.hooksPath .githooks (the pre-push warning)" >&2
fi
echo "local fast commits:"
git log --oneline "main..HEAD"
echo "local only: run scripts/harden.sh before any push."
