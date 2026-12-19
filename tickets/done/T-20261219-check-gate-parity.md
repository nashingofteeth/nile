kind: ticket
status: done
area: tooling
branch: feat/check-gate-parity
parent:
blocked-by:

# Align CI with the check gate

## Context

The local gate and CI duplicated their command lists and drifted:
`check.yml` omitted `scripts/complexity-budget.sh` (self-test and live),
headless clippy and both Python suites; `docs.yml` omitted the AGENTS.md
line budget and the docs contract tests. `complexity-budget.sh` also used
GNU-only `grep -z`/`xargs -r`, so running it on macOS would fail. The CI
workaround should call the gate modes instead of maintaining a second list.

## Acceptance

- [x] `scripts/check.sh --docs` runs the markdown-only static/docs/contract
      subset plus the Rust tests that read Markdown docs; Linux CI runs the
      full gate with `CHECK_SKIP_INSTALL=1` plus the install/alias smoke
      check; macOS CI runs `--quick` plus the release build; `docs.yml`
      calls `--docs`.
- [x] `check.sh` requires shellcheck when `CHECK_REQUIRE_SHELLCHECK=1` (CI),
      rejecting a missing tool instead of silently skipping; local runs keep
      the documented warning.
- [x] `complexity-budget.sh` scans tracked Rust files without `grep -z` or
      `xargs -r`; its self-test and live check pass with macOS-compatible
      commands.
- [x] `scripts/tests/test_gate_workflow_contract.py` pins the workflow-to-
      check.sh wiring, required gate commands, docs-mode coverage and
      portable complexity scan.
- [x] Docs (`docs/worktrees.md`) describe the CI commands matching the gate;
      full `scripts/check.sh` and the new tests pass.

## Plan

- Add `--docs` and strict shellcheck handling to `scripts/check.sh`.
- Replace duplicated CI commands with `check.sh` invocations, retaining the
  live-session fallback guard and the Linux installer/alias smoke check.
- Make `complexity-budget.sh` use a null-safe Git listing loop instead of
  GNU grep/xargs flags, and extend its self-test for the no-file case if
  useful.
- Add the Python workflow contract test; update docs/worktrees.md within its
  line ceiling.
- Run focused tests, then the full gate; review and report.

## Outcome

Implemented on `feat/check-gate-parity` (not merged/pushed). CI no longer
keeps a duplicate command list: Linux runs `CHECK_SKIP_INSTALL=1
CHECK_REQUIRE_SHELLCHECK=1 ./scripts/check.sh` then smoke-checks
`scripts/install.sh` and the `nle` alias; macOS runs
`CHECK_REQUIRE_SHELLCHECK=1 ./scripts/check.sh --quick` plus the release
build; `docs.yml` runs `scripts/check.sh --docs`. `--docs` runs the static
budgets/standards/docs/version/tickets guards, the Python contract suites and
the focused Rust tests that consume Markdown (`tests::docs_grammar` and the
course SKILL test), while skipping full tests/clippy/release/install/demo.

`complexity-budget.sh` replaces GNU-only `grep -z`/`xargs -r` with a
null-delimited Git listing loop and bash array; the listing writes through a
temp file so a failed `git ls-files` aborts instead of masquerading as an
empty scan (self-test fixture included). `scripts/tests/
test_gate_workflow_contract.py` asserts comment-stripped workflow env/steps,
check.sh commands, docs-mode Rust coverage, docs text and the portable scan.
`docs/worktrees.md` stays within its 143-line ceiling and describes the CI
modes and strict CI shellcheck setting; `scripts/shellcheck-targets` says
check.sh owns the list locally and in CI.

Review F01.1–F01.2, F02.1.1 and F03.1–F03.2 fixed: failing Git listing now
fails complexity-budget, its self-test fixture runs after the baseline exists
with `LC_ALL=C` and asserts the Git error (not the missing-baseline error),
the contract test strips YAML comments before asserting workflow env/steps,
and the docs cargo filters run through `run_docs_tests`, which fails when no
tests match; the contract test also pins the filter names in source.

Verification: `./scripts/check.sh --docs` passed (47 Python tests, 7
docs_grammar tests, 1 course skill test); `CHECK_SKIP_INSTALL=1
./scripts/check.sh` passed all static checks, the 17 visual sidecar tests,
47 scripts tests, clippy default+headless, rustdoc, 4,248 tests (3,394
default + 854 headless; 0 failed/ignored), release build and demo. Local
shellcheck is not installed, so the local gate warned/skipped it; CI sets
`CHECK_REQUIRE_SHELLCHECK=1` and runs it with shellcheck installed.
