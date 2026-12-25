kind: ticket
status: done
area: tooling
branch: feat/structure-audit-remediation
parent:
blocked-by:

# Structure audit remediation: split stores, MCP split, CI, hotspots, test isolation, fixtures

## Context

The read-only structure/design audit found `nle-core` still owning filesystem
stores despite its pure-model contract, an ambiguous split between `nile mcp`
and `nile-mcp`, a macOS CI runner that never reaches steps, a handful of
hard-to-review functions, package tests that assume sibling build artifacts,
and fixture docs/benchmark defaults that drift from the gate. The user chose
to split stores out of `nle-core`, make the MCP surface split explicit, and
address the remaining audit items in one remediation branch.

## Acceptance

- [x] New `nle-store` crate owns per-project state paths plus project,
      document/history, register, report, intent/approval, job and analysis
      sidecar persistence; `nle-core` production remains pure (no filesystem,
      process or network I/O) and its public model/check APIs take a pure
      analysis-view trait. Boundary guard/tests and docs/standards updated.
- [x] `nile mcp` (in-process editor adapter, writer/lock owner) and
      `nile-mcp` (read-only protocol bridge) have an explicit documented
      contract, non-overlapping tool/ownership matrix and guarded tests.
- [x] macOS CI uses an available pinned runner and keeps the documented
      macOS coverage path.
- [x] Largest complexity hotspots are split into focused helpers, with
      complexity baseline ratcheted down and behavior tests preserved.
- [x] Package-level tests for `nile-mcp` and `clip-expert` are self-contained
      (do not depend on an unbuilt sibling or ambient environment).
- [x] Fixture README and benchmark defaults match the gate contract; stale
      local worktrees/branches are cleaned after confirming they are safe.
- [x] Full branch gate, review, close, merge --no-ff, full main gate, push and
      CI tracking complete.

## Plan

1. `nle-store` split: move `state`, sidecar/analysis stores, Intent/Job
   stores and persistence impls to the new crate via extension traits and a
   pure `nle_core::analysis::AnalysisSource` seam; migrate call sites/tests;
   add purity boundary guard and dependency/docs updates.
2. Explicit MCP split: document/guard the two surfaces and add matrix tests.
3. CI/macOS runner fix.
4. Complexity hotspot splits and baseline update.
5. Self-contained package tests.
6. Fixture docs/benchmark defaults and stale worktree cleanup.
7. Focused tests, full gate, review, fixes, merge, main gate, push.

## Outcome

Landed on `feat/structure-audit-remediation` (implementation `d06d3b30`,
docs/CI `ef9b40fc`, plus review-fix commit):

- `nle-store`: new workspace crate owns `.nile/` state paths plus project,
  document/history, register, report, intent/approval, job and analysis
  stores via extension traits (`ProjectStore`, `DocumentStore`,
  `HistoriesStore`, `RenderReportStore`, `ApprovalPolicyStore`) and
  `ProductFreshness`; `nle-core` production is filesystem/process/network
  free and pure checks take `AnalysisSource`/`EmptyAnalysis`. Store tests
  moved to `crates/nle-store/src/tests/`, pure tests kept an in-memory
  `TestAnalysis`. `scripts/standards-boundaries.sh` rejects `std::fs`,
  tempfile, `std::path::absolute`, and Path probe methods in production
  core; dependency allowlist includes `nle-store`.
- MCP split: `nile mcp` (in-process writer/lock owner, history actor
  `nile-mcp-editor`) and `nile-mcp` (read-only socket bridge) have explicit
  contracts in code/docs and separate tool catalogs guarded by tests; the
  bridge forbids writer/action/job/approval tools and never touches
  project bytes or `serve.lock`.
- macOS CI pinned to `macos-15` with workflow contract test; package tests
  (`nile-mcp`, `clip-expert`, `course-expert`) locate `NILE_BIN`, a sibling
  `nile`, or lazily build `-p nile`.
- Hotspots: `main` dispatch split into `dispatch.rs`; sequence and normal
  key handlers split; `run_action` split with exhaustive outer match and
  `every_sample_action_dispatches`; subject checks split into
  validation/geometry/box/frame helpers; graph multi-track emitters moved
  to `track/emit.rs`; course materials renderer moved to
  `report/materials.rs` and helpers. Complexity baseline ratcheted from 39
  to 21 entries; line/doc budgets green.
- Fixtures/benchmark: README now marks `benchmark.json` as gated and the
  rest as optional QA; `benchmark.py` resolves `--nile`/`NILE_BIN`, local
  target debug/release, then PATH; stale local worktrees/branches removed.
- Review findings F01.1–F08.1 fixed (Path probe guard + self-test,
  exhaustive dispatch + sample test, writer actor rename, stale
  standards/docs guard pointers, stale refuse-live-session comment,
  test-gated `group_newest_for_test`).

Gate: branch `CHECK_SKIP_INSTALL=1 ./scripts/check.sh` passed
`4693 passed, 0 failed, 0 ignored`; budgets/standards/boundaries/clippy/
rustdoc/release/demo green (local shellcheck unavailable; CI runs it).
Deferred: none.
