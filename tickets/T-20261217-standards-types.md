kind: ticket
status: active
area: tooling
branch: feat/standards-types
parent: T-20261217-standards-as-checks
blocked-by:

# Standards Slice 3: types over prose rules

## Context

Slice 0 classified track-scoped edit conventions, 0/1-based addressing and
boundary percentage rules as code-shape: they should become types/APIs so the
bad states cannot reach edit paths instead of relying on prose.

## Acceptance

- [ ] Validated non-zero `TrackNo` (or equivalent) replaces raw track indices
  at edit boundaries so 0 cannot reach paths; stale track returns
  `TrackNotFound`; tests cover the distinguishing case.
- [ ] Typed clip/transition id boundary or newtype where index/id confusion is
  a bug class; existing id tests stay green.
- [ ] Speed/model time boundary types encode rate vs percentage (CLI/TUI
  percentage, model rate) and checked frame/seconds conversions where prose
  previously warned.
- [ ] Playhead/sequence cursor type encodes the per-sequence cursor and clamp
  to `last_frame` where feasible, with compile/test coverage.
- [ ] The shared CLI/TUI/serve session boundary stays one loaded/edited/saved
  entry API (no parallel session paths), documented and test-covered.
- [ ] Each refactor names the Rust concept (newtype/typestate/exhaustive
  match) and deletes the corresponding prose rule once enforced; registry
  entries move to `enforced` or are removed; full gate passes.

## Plan

- Start with `TrackNo`/track index and percentage-vs-rate boundary, since they
  delete repetitive prose and existing call sites are known.
- Keep serialization/model compatibility rules: project/history version bumps
  require explicit approval; no silent migration.
- Add focused unit/behaviour tests and update `docs/standards.toml`.

## Outcome
