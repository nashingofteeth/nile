kind: ticket
status: active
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
- [ ] `scripts/check.sh --changed` derives the mode from the working-tree/
      branch diff: `.md`-only changes run the docs gate, anything else runs
      `--quick`, and it refuses/handles an empty diff deterministically with a
      clear message (the exact policy is documented in the script header).
- [ ] The docs gate path runs the documented markdown-only checks including
      `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`, so
      `scripts/check.sh --docs` matches the AGENTS.md markdown-only contract;
      `--changed` on a docs-only change invokes the same path.
- [ ] `scripts/tests/test_gate_workflow_contract.py` (or a sibling contract
      test) covers docs-only → `--docs`-equivalent, code → `--quick`-equivalent,
      mixed paths, empty diff and asserts `cargo doc -D warnings` is present in
      the docs gate/output; existing workflow contract assertions stay green.
- [ ] `scripts/check.sh --help`/usage and the script header document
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
