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
- [x] Internal dependencies are allowlisted per crate directory and resolved
      by actual package identity (`package` field when present, falling back to
      the dependency key): `nle-core` has none,
      `nle-protocol`/`nle-store`/`nle-ffmpeg` only `nle-core`,
      `nle-expert-kit` core+protocol, CLI/MCP only their existing stack, and
      experts only protocol-client crates (plus their dev-only store dep).
- [x] Boundary self-test and Python contract tests cover a forbidden external
      dependency under `.review`, I/O-crate dependencies from pure crates,
      renamed dependency package identities, a mismatched package name in a
      known crate directory, and the expert runtime/dev allowlist split;
      docs/PLAN/ticket current; branch quick gate recorded below (the full
      `scripts/check.sh` gate runs on `main` after merge).

## Plan
- Use `cargo.relative_to(root).parts` for ignored path components.
- Add `ALLOWED_INTERNAL_BY_DIR` (crate directory -> expected package name and
  allowed internal dependencies) plus expert-dev allowances, and reject
  disallowed internal dependencies with a package-specific error.
- Resolve each dependency's actual package from Cargo's `package` field in all
  dependency tables, including `[workspace.dependencies]`.
- Extend the bash self-tests and `test_standards_maintenance_contract.py`.

## Outcome
- Branch `fix/audit-boundary-guards`, commits `3fb9ed44`..`50549c94` (implementation commits `3fb9ed44`, `612c0379`).
- `scripts/standards-boundaries.sh` filters ignored path components relative to
  the workspace root, so checkouts under `.review`/`.worktrees` still enforce
  the dependency allowlist. Internal dependencies are checked per crate
  directory (`ALLOWED_INTERNAL_BY_DIR`, with explicit expert runtime/dev sets)
  and by actual package identity (Cargo `package` renames in normal/dev/build,
  target-specific and workspace dependency tables), so pure crates cannot pull
  in I/O crates through a renamed dependency.
- Tests: boundary self-test covers `nle-core -> nle-store`,
  `nle-protocol -> nle-ffmpeg`, renamed internal and workspace dependencies, a
  known crate directory with a mismatched package name, expert runtime
  `nle-store` refusal plus dev-only acceptance, and a forbidden external
  dependency under a `.review` path; Python maintenance contract tests cover
  the same guard paths plus the `.review` checkout.
- Quick gate (`scripts/check.sh --quick`): 4,929 passed, 0 failed, 0 ignored.
  The full `scripts/check.sh` gate runs on `main` after merge; it is not
  claimed here as observed on the branch.
- Residual risk: the `.review` contract test copies the current repo, so the
  full Python maintenance suite remains the slower guard.
