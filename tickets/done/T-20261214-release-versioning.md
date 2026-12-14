kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch: feat/release-versioning
parent:
blocked-by:

# Give the product a release identity

## Context
The schema versions are explicit (project v27, history v30, protocol v6,
render 14, evidence 2), but the product is `0.1.0` with no git tags and a
`nile --version` that names only the package. A binary and a project file
cannot be matched from the CLI, and the installed binary has no release name.

## Acceptance
- [x] Workspace version is `0.2.0`; `Cargo.lock` follows.
- [x] `nile --version` prints the product version plus every schema version
      (`project`, `history`, `protocol`, `render`, `evidence`); a test pins it.
- [x] README/docs state the release/bump policy: SemVer `0.x`, tags `vX.Y.Z`,
      minor for schema/protocol/CLI-breaking changes, patch for fixes; the
      schema constants stay independent.
- [x] `docs/history.md` records the first tagged release after the merge.
- [x] Tag `v0.2.0` on the merged `main` commit and push it.
- [x] Focused tests; full gate on the branch and again on `main` after merge.

## Plan
1. Bump `Cargo.toml` to `0.2.0`.
2. Build the long version string from the constants; parse with a dynamic
   clap command so the string is not duplicated.
3. Add a binary test for `--version`; document the policy in README and
   `docs/history.md`.
4. Merge, tag `v0.2.0`, push the tag.

## Outcome
Merged to `main` as `189560e3` (`Merge feat/release-versioning: v0.2.0
release identity`) and tagged **`v0.2.0`** (annotated, pushed). The branch was
reviewed and deleted.

- Workspace is `0.2.0`; `Cargo.lock` follows.
- `nile --version` prints `nile 0.2.0 (project v27, history v30, protocol v6,
  render 14, evidence 2)`, built from the constants; a binary test pins the
  full line and a unit test pins every schema.
- README and `docs/history.md` record the tag/SemVer policy.
- Full gate on `main` (with install): 3651 passed / 0 failed (default 2946 +
  headless 705), release + demo. `~/.cargo/bin/nile` is now the installed
  v0.2.0 binary.
