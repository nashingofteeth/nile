#!/usr/bin/env bash
# Parity snapshots: the visible command tree, the real `nile <path> --help`
# output for both feature sets, the TUI `:help` text and the protocol wire /
# action catalog. `check` compares; `capture` deliberately rewrites the
# tracked files under scripts/parity/ for review.
#
# Capture requires both markers; a stray UPDATE_PARITY alone does nothing.
#
# Usage: scripts/parity.sh [check|capture]
set -euo pipefail
cd "$(dirname "$0")/.."

mode=${1:-check}
case "$mode" in
  check)
    unset UPDATE_PARITY PARITY_CAPTURE
    ;;
  capture)
    export UPDATE_PARITY=1 PARITY_CAPTURE=1
    ;;
  *)
    echo "usage: scripts/parity.sh [check|capture]" >&2
    exit 2
    ;;
esac

# The unit test writes cli-paths*.txt; the integration test reads those and
# writes cli-help*.txt. Order matters on capture; on check it is just reads.
cargo test -p nile --bin nile tests::grammar
cargo test -p nile --bin nile tests::actions
cargo test -p nile --test help
cargo test -p nile --no-default-features --bin nile tests::grammar
cargo test -p nile --no-default-features --bin nile tests::actions
cargo test -p nile --no-default-features --test help
cargo test -p nle-protocol --test parity
