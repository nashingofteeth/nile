#!/usr/bin/env bash
# Fast local iteration: build, install and commit on the local `fast` branch.
#
# This lane is deliberately local-only: it skips `scripts/check.sh` and CI.
# Nothing leaves the machine until `scripts/harden.sh` has merged the batch
# and the full gate has passed on a `harden/*` branch. Agents: read
# `docs/fast-lane.md`; `/fast-lane` loads the same contract.
#
# Usage:
#   scripts/fast.sh --init                      # create/sync .worktrees/fast
#   scripts/fast.sh --status                    # base, ahead/behind, installed version
#   scripts/fast.sh --sync                      # reset a clean, commit-free fast to main
#   scripts/fast.sh [--release|--debug] [--no-install] "message"
#
# The default build is release (the binary you actually run) and installs
# `nile` + the `nle` symlink into $CARGO_HOME/bin. `--debug` keeps the loop
# faster; `--no-install` just builds. `--init`/`--status`/`--sync` never build.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'
}

init=0
status=0
sync=0
release=1
install=1
message=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --init) init=1; shift ;;
    --status) status=1; shift ;;
    --sync) sync=1; shift ;;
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

fast_worktree() {
  git worktree list --porcelain | awk '
    /^worktree / { path = $0; sub(/^worktree /, "", path) }
    /^branch refs\/heads\/fast$/ { print path; exit }
  '
}

bin_dir="${CARGO_HOME:-$HOME/.cargo}/bin"
installed_version() {
  if [ -x "$bin_dir/nile" ]; then
    "$bin_dir/nile" --version 2>/dev/null || echo "(could not run $bin_dir/nile)"
  else
    echo "(not installed at $bin_dir/nile)"
  fi
}

if [ "$status" -eq 1 ]; then
  path=$(fast_worktree)
  if ! git rev-parse --verify --quiet fast >/dev/null; then
    echo "fast branch: missing — run scripts/fast.sh --init from main"
    echo "installed: $(installed_version)"
    exit 0
  fi
  echo "fast branch: $(git rev-parse --short fast) $(git log -1 --format=%s fast)"
  if [ -n "$path" ]; then
    dirty=$(git -C "$path" status --porcelain | wc -l | tr -d ' ')
    if [ "$dirty" = 0 ]; then
      echo "fast worktree: $path (clean)"
    else
      echo "fast worktree: $path ($dirty uncommitted change(s))"
    fi
  else
    echo "fast worktree: (none; run scripts/fast.sh --init from main)"
  fi
  echo "base: main $(git rev-parse --short main)"
  echo "ahead of main: $(git rev-list --count main..fast) commit(s)"
  echo "behind main: $(git rev-list --count fast..main) commit(s)"
  echo "installed: $(installed_version)"
  exit 0
fi

if [ "$init" -eq 1 ]; then
  branch=$(git rev-parse --abbrev-ref HEAD)
  if [ "$branch" != "main" ]; then
    echo "fast.sh --init: run this from main (currently $branch)" >&2
    exit 2
  fi
  path=$(fast_worktree)
  if [ -z "$path" ]; then
    if [ -e .worktrees/fast ]; then
      echo "fast.sh --init: .worktrees/fast exists but is not a git worktree on branch fast; remove or fix it" >&2
      exit 1
    fi
    if git show-ref --verify --quiet refs/heads/fast; then
      git worktree add .worktrees/fast fast
    else
      git worktree add .worktrees/fast -b fast main
    fi
    path=$(fast_worktree)
  fi
  if [ -z "$path" ]; then
    echo "fast.sh --init: could not create a worktree for fast" >&2
    exit 1
  fi
  git config core.hooksPath .githooks
  ahead=$(git rev-list --count main..fast)
  if [ -n "$(git -C "$path" status --porcelain)" ]; then
    echo "fast worktree has uncommitted changes; leaving it as is"
  elif [ "$ahead" -eq 0 ] && [ "$(git rev-parse fast)" != "$(git rev-parse main)" ]; then
    git -C "$path" reset --hard main >/dev/null
    echo "synced fast to main ($(git rev-parse --short main))"
  fi
  echo "fast worktree ready: $(pwd)/.worktrees/fast"
  echo "next: cd .worktrees/fast && scripts/fast.sh --release \"message\""
  exit 0
fi

if [ "$sync" -eq 1 ]; then
  branch=$(git rev-parse --abbrev-ref HEAD)
  if [ "$branch" != "main" ]; then
    echo "fast.sh --sync: run this from main (currently $branch)" >&2
    exit 2
  fi
  path=$(fast_worktree)
  if [ -z "$path" ]; then
    echo "fast.sh --sync: no worktree checks out fast; run scripts/fast.sh --init" >&2
    exit 1
  fi
  if [ -n "$(git -C "$path" status --porcelain)" ]; then
    echo "fast.sh --sync: fast has uncommitted changes; commit or discard them" >&2
    exit 1
  fi
  ahead=$(git rev-list --count main..fast)
  if [ "$ahead" -ne 0 ]; then
    echo "fast.sh --sync: fast has $ahead local commit(s); harden them or use scripts/harden.sh --reset-fast after merge" >&2
    exit 1
  fi
  git -C "$path" reset --hard main >/dev/null
  echo "fast reset to $(git rev-parse --short main)"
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
  mkdir -p "$bin_dir"
  install -m 755 "$binary" "$bin_dir/nile"
  ln -sf nile "$bin_dir/nle"
  echo "installed $bin_dir/nile: $(installed_version)"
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
