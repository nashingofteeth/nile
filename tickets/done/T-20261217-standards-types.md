kind: ticket
status: done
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

- [x] Validated non-zero `TrackNo` (or equivalent) replaces raw track indices
  at edit boundaries so 0 cannot reach paths; stale track returns
  `TrackNotFound`; tests cover the distinguishing case.
- [x] Typed clip/transition id boundary or newtype where index/id confusion is
  a bug class; existing id tests stay green.
- [x] Speed/model time boundary types encode rate vs percentage (CLI/TUI
  percentage, model rate) and checked frame/seconds conversions where prose
  previously warned.
- [x] Playhead/sequence cursor type encodes the per-sequence cursor and clamp
  to `last_frame` where feasible, with compile/test coverage.
- [x] The shared CLI/TUI/serve session boundary stays one loaded/edited/saved
  entry API (no parallel session paths), documented and test-covered.
- [x] Each refactor names the Rust concept (newtype/typestate/exhaustive
  match) and deletes the corresponding prose rule once enforced; registry
  entries move to `enforced` or are removed; full gate passes.

## Plan

- Start with `TrackNo`/track index and percentage-vs-rate boundary, since they
  delete repetitive prose and existing call sites are known.
- Keep serialization/model compatibility rules: project/history version bumps
  require explicit approval; no silent migration.
- Add focused unit/behaviour tests and update `docs/standards.toml`.

## Outcome

Implemented validated boundary newtypes (Rust: make invalid states
unrepresentable) without bumping `PROJECT_VERSION`/`HISTORY_VERSION`:

- `TrackNo` (`NonZeroUsize`, 1-based) validates `--track`/:cmd and `cli_index`
  (0 refused, `.index()` converts to the 0-based model index); stale track
  still returns `TrackNotFound` (distinguishing test in `parse_track.rs`).
- `SegmentId` validates `--clip` and CLI `remove`/`speed` ids (`1..=u32::MAX-1`,
  zero/reserved refused; `ParseDefaults.clip` validated too); `Project::validate`
  now refuses stored zero segment ids (`ProjectError::IdZero`) so old/hand-edited
  files cannot bypass the boundary.
- `SpeedPercent` separates the user percentage from the model rate with exact
  checked conversion; CLI and `:cmd` parse through it.
- `SequenceCursor` clamps `[0, last_frame]`; `Sequence::cursor()` returns a
  clamped cursor, `set_cursor`/`Project::set_playhead`/clamp/invariants use it.
- `session/mod.rs` documents the shared edit path; `session_boundary.rs`
  contract test scans production sources with an explicit allowlist/reason for
  rebuild/import/scratch-dump helpers.

Review fixes F03.1–F03.6: zero id validation; cursor clamping; broader session
boundary scan; parser/CLI boundary tests; deleted the now-enforced AGENTS
session and `--clip`/`--track` rules (renumbered registry pointers); `TrackNo`
moved under `project` to keep the `lib.rs` pub budget. The core `*_on` API
convention (AGENTS.15) remains for Slice 4 prose collapse because `TrackNo`
covers the user boundary while model ops keep 0-based track indices.

Verification: `cargo test -p nle-core --lib` (990 passed), `cargo test -p nile
--bin nile` (856 passed), `scripts/standards.sh` (424 rules, 52 enforced on
the rebased main tree), budget guards, and full `scripts/check.sh` (`4119
passed, 0 failed, 0 ignored`: 3305 default + 814 headless; demo passed;
project v30/history v33). Review findings F03.1–F03.6 closed on the branch.
