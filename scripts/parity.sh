#!/usr/bin/env bash
# Parity snapshots: the recursive CLI help tree, the TUI `:help` text and the
# protocol wire catalog. `check` compares; `capture` deliberately rewrites the
# tracked files under scripts/parity/ for review.
#
# Usage: scripts/parity.sh [check|capture]
set -euo pipefail
cd "$(dirname "$0")/.."

mode=${1:-check}
case "$mode" in
  check)
    unset UPDATE_PARITY
    ;;
  capture)
    export UPDATE_PARITY=1
    ;;
  *)
    echo "usage: scripts/parity.sh [check|capture]" >&2
    exit 2
    ;;
esac

cargo test -p nile --bin nile tests::grammar::help
cargo test -p nile --test help
cargo test -p nle-protocol --test parity
