kind: ticket
status: done
area: tooling
branch: feat/check-mode-auto
parent:
blocked-by:

# Add automatic gate-mode selection and docs-gate parity

## Context
`AGENTS.md` says markdown-only changes skip the full gate for specific checks
and still require `cargo doc -D warnings`, while choosing between
`scripts/check.sh --docs`, `--quick` and the full gate is left to the agent.
`scripts/check.sh --docs` does not run `cargo doc`, so the documented
markdown-only path is not a single deterministic command and agents can pick
the wrong mode or omit rustdoc.

## Acceptance
- [x] `scripts/check.sh --changed` derives the mode from the working-tree/
      branch diff: `.md`-only changes run the docs gate, anything else runs
      `--quick`, and it refuses/handles an empty diff deterministically with a
      clear message (the exact policy is documented in the script header).
- [x] The docs gate path runs the documented markdown-only checks including
      `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`, so
      `scripts/check.sh --docs` matches the AGENTS.md markdown-only contract;
      `--changed` on a docs-only change invokes the same path.
- [x] `scripts/tests/test_gate_workflow_contract.py` (or a sibling contract
      test) covers docs-only → `--docs`-equivalent, code → `--quick`-equivalent,
      mixed paths, empty diff and asserts `cargo doc -D warnings` is present in
      the docs gate/output; existing workflow contract assertions stay green.
- [x] `scripts/check.sh --help`/usage and the script header document
      `--changed`; `scripts/shellcheck-targets` passes shellcheck;
      `scripts/check.sh --docs` and the scripts contract unittest suite pass.

## Plan
- Add a `--changed` mode that compares `HEAD`/index/working tree (including
  untracked non-ignored files) against the base (`origin/main` when present,
  else `main`) and only picks docs when every changed path is Markdown; keep
  explicit `--docs`/`--quick` behavior unchanged except for cargo doc parity.
- Avoid spawning the full gate from tests: expose the mode decision as a small
  testable helper or `--print-mode` dry-run, then shell out as today.
- Add contract fixtures and update the script header plus any doc sentence
  that names the markdown-only command.

## Outcome

Closed on `feat/check-mode-auto` (`5bf2354f`): `scripts/check.sh` has
`--changed` (Markdown-only diff against `origin/main`, else `main`, else `HEAD`
runs the docs gate; anything else runs `--quick`; an empty diff prints a
clear no-changes line and exits 0), `--help`/usage and the header document the
modes, and `--print-mode` exposes the decision for tests. The docs gate now
runs `git diff --check` and `RUSTDOCFLAGS="-D warnings" cargo doc --locked
--no-deps`; the contract test covers docs-only, code, mixed, empty, committed
branch and origin/main-base cases.

Gate: `scripts/check.sh --docs` passed (including cargo doc); local shellcheck
skipped (CI runs it).

Review fixes: `changed_mode` filters blank lines and walks paths without a
`grep -q` SIGPIPE pipeline, so untracked-only docs changes select the docs
gate and large mixed diffs select `--quick`; contract tests cover both.
Shellcheck (v0.10.0) is clean on the touched scripts and `scripts/check.sh
--docs` was rerun after the fix.

Deviations/residual risk: the base prefers `origin/main` when the ref exists,
so a stale local `origin/main` can include unrelated non-Markdown changes and
pick `--quick`; `--print-mode` is a dry-run helper; `--changed` rejects
non-git trees with exit 2.
