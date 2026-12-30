kind: ticket
status: done
area: tooling
branch: fix/audit-boundary-guards
parent:
blocked-by:

# Fix boundary-guard path filtering and internal dependency allowlist

## Context
The 2026-12-30 audit found the boundary guard skipped every crate Cargo.toml
when the checkout path contained `.review`, `.worktrees`, `.git` or `target`
(S21 F01.1), and allowed any nile crate to depend on any internal crate so
pure crates could pull in I/O crates (S21 F01.2). Contract tests also only ran
from paths without `.review`.

## Acceptance
- [x] Dependency scanning checks path components relative to the workspace
      root, so a checkout under `.review/...` or `.worktrees/...` still
      enforces the frozen allowlist.
- [x] Internal dependencies are allowlisted per package: `nle-core` has none,
      `nle-protocol`/`nle-store`/`nle-ffmpeg` only `nle-core`,
      `nle-expert-kit` core+protocol, CLI/MCP only their existing stack, and
      experts only protocol-client crates (plus their dev-only store dep).
- [x] Boundary self-test and Python contract tests cover a forbidden external
      dependency under `.review` and I/O-crate dependencies from pure crates;
      docs/PLAN/ticket current; full gate passes.

## Plan
- Use `cargo.relative_to(root).parts` for ignored path components.
- Add `ALLOWED_INTERNAL_BY_PACKAGE` plus expert-dev allowances and reject
  disallowed internal dependencies with a package-specific error.
- Extend the bash self-tests and `test_standards_maintenance_contract.py`.

## Outcome
- Branch `fix/audit-boundary-guards`.
- `scripts/standards-boundaries.sh` filters ignored path components relative to
  the workspace root, so checkouts under `.review`/`.worktrees` still enforce
  the dependency allowlist. Internal dependencies are checked per package
  (`ALLOWED_INTERNAL_BY_PACKAGE`, with explicit expert runtime/dev sets), so
  pure crates cannot pull in I/O crates.
- Tests: boundary self-test covers `nle-core -> nle-store`,
  `nle-protocol -> nle-ffmpeg`, and a forbidden external dependency under a
  `.review` path; Python maintenance contract tests cover both pure-crate I/O
  dependency refusals and the `.review` path.
- Quick gate (`scripts/check.sh --quick`): 4,929 passed, 0 failed, 0 ignored.
- Residual risk: the `.review` contract test copies the current repo, so the
  full Python maintenance suite remains the slower guard.
