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
#
# Cargo suites print a `passed, failed, ignored` line and the run ends with
# `test totals`; quote those instead of re-running `cargo test`. The python
# suites print `Ran N tests`/`OK` and are not in those totals, and `test
# totals` counts the headless `-p nile` rerun as its own executions.
set -euo pipefail
cd "$(dirname "$0")/.."

# A stray parity-capture marker must not rewrite the tracked goldens during
# the gate; capture is only reachable through scripts/parity.sh.
unset UPDATE_PARITY PARITY_CAPTURE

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
./scripts/doc-budget.sh --self-test          # guard the doc line ceilings
./scripts/doc-budget.sh
./scripts/standards.sh --self-test           # guard the standards registry + bullet coverage
./scripts/standards.sh
./scripts/standards-boundaries.sh --self-test # crate/expert/dependency/ffmpeg/mpv guards
./scripts/standards-boundaries.sh
./scripts/complexity-budget.sh --self-test    # guard the function/pub/allow refusals
./scripts/complexity-budget.sh                # fns/pub/allow ratchet (only shrinks)
./scripts/docs-paths.sh --self-test           # guard the doc-path guard
./scripts/docs-paths.sh                       # docs name only paths that exist
./scripts/version-check.sh --self-test
./scripts/version-check.sh                    # constants and their prose agree
./scripts/tickets.sh --self-test              # guard the ticket guard
./scripts/tickets.sh check                    # work items are well-formed
# Pure sidecar helpers; no OpenCV/model install needed.
if command -v python3 >/dev/null; then
  python3 -m unittest discover -s python/ml -p 'test_*.py'
  if [ -d scripts/tests ]; then
    python3 -m unittest discover -s scripts/tests -p 'test_*.py'
  fi
else
  echo "python3 not installed — skipping sidecar unit tests" >&2
fi
if command -v shellcheck >/dev/null; then    # CI always has it
  ./scripts/shellcheck-targets | xargs shellcheck
else
  echo "shellcheck not installed — skipping (CI runs it)" >&2
fi
cargo clippy --locked --all-targets -- -D warnings   # warnings are errors
# The headless feature set has its own dead-code surface (`tui` is default).
cargo clippy --locked -p nile --no-default-features --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps  # broken doc links fail

# Stream a suite while counting its `test result:` lines, so a report can
# quote the totals instead of paying for a second `cargo test` run.
tests_passed=0
tests_failed=0
tests_ignored=0
run_tests() {
  local label=$1
  shift
  local log status=0 passed failed ignored
  log=$(mktemp)
  "$@" 2>&1 | tee "$log" || status=$?
  read -r passed failed ignored < <(
    awk '/^test result:/ {p += $4; f += $6; i += $8} END {print p + 0, f + 0, i + 0}' "$log"
  )
  rm -f "$log"
  printf '%s: %d passed, %d failed, %d ignored\n' \
    "$label" "$passed" "$failed" "$ignored"
  tests_passed=$((tests_passed + passed))
  tests_failed=$((tests_failed + failed))
  tests_ignored=$((tests_ignored + ignored))
  return "$status"
}

tests_status=0
run_tests "tests (default)" cargo test --locked || tests_status=$?
if [ "$tests_status" -eq 0 ]; then
  run_tests "tests (headless)" cargo test --locked -p nile --no-default-features || tests_status=$?
fi
printf 'test totals: %d passed, %d failed, %d ignored\n' \
  "$tests_passed" "$tests_failed" "$tests_ignored"
[ "$tests_status" -eq 0 ] || exit "$tests_status"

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
