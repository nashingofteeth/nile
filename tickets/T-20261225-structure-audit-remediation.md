kind: ticket
status: active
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

- [ ] New `nle-store` crate owns per-project state paths plus project,
      document/history, register, report, intent/approval, job and analysis
      sidecar persistence; `nle-core` production remains pure (no filesystem,
      process or network I/O) and its public model/check APIs take a pure
      analysis-view trait. Boundary guard/tests and docs/standards updated.
- [ ] `nile mcp` (in-process editor adapter, writer/lock owner) and
      `nile-mcp` (read-only protocol bridge) have an explicit documented
      contract, non-overlapping tool/ownership matrix and guarded tests.
- [ ] macOS CI uses an available pinned runner and keeps the documented
      macOS coverage path.
- [ ] Largest complexity hotspots are split into focused helpers, with
      complexity baseline ratcheted down and behavior tests preserved.
- [ ] Package-level tests for `nile-mcp` and `clip-expert` are self-contained
      (do not depend on an unbuilt sibling or ambient environment).
- [ ] Fixture README and benchmark defaults match the gate contract; stale
      local worktrees/branches are cleaned after confirming they are safe.
- [ ] Full branch gate, review, close, merge --no-ff, full main gate, push and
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
