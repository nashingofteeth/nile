#!/usr/bin/env bash
# The verify-before-every-commit sequence (see AGENTS.md "Verify before every
# commit"). Run from anywhere: it enters the repo root first.
#
# Usage: scripts/check.sh [--quick]
#
#   (default)  The merge gate: everything below plus the release build,
#              `scripts/install.sh` and `demo.sh` (CHECK_SKIP_INSTALL=1 skips
#              only the install).
#   --quick    The per-slice loop: the same compiler/test gates, minus the
#              release build, install and demo. Run the full gate on `main`
#              before a merge.
set -euo pipefail
cd "$(dirname "$0")/.."

quick=0
for arg in "$@"; do
  case "$arg" in
    --quick) quick=1 ;;
    *)
      echo "usage: $0 [--quick]" >&2
      exit 2
      ;;
  esac
done

# Fail before the long gate: the final demo step rebuilds demo-sandbox/.
./scripts/refuse-live-session demo-sandbox/nile.json

cargo fmt --all --check                      # formatting is enforced
./scripts/line-budget.sh                     # new files <=800; grandfathered only shrink
./scripts/docs-paths.sh --self-test           # guard the doc-path guard
./scripts/docs-paths.sh                       # docs name only paths that exist
if command -v shellcheck >/dev/null; then    # CI always has it
  shellcheck scripts/check.sh scripts/docs-paths.sh scripts/line-budget.sh scripts/install.sh scripts/refuse-live-session demo.sh
else
  echo "shellcheck not installed — skipping (CI runs it)" >&2
fi
cargo clippy --locked --all-targets -- -D warnings   # warnings are errors
# The headless feature set has its own dead-code surface (`tui` is default).
cargo clippy --locked -p nile --no-default-features --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps  # broken doc links fail
cargo test --locked                          # unit + behaviour + hostile batteries
cargo test --locked -p nile --no-default-features  # headless variant

if [ "$quick" = "1" ]; then
  echo "check.sh --quick: skipped the release build, install and demo"
  exit 0
fi

cargo build --locked --release
if [ "${CHECK_SKIP_INSTALL:-0}" = "1" ]; then
  echo "skipping install (CHECK_SKIP_INSTALL=1)"
else
  ./scripts/install.sh
fi
./demo.sh                                    # end-to-end pixel checks (release binary)
