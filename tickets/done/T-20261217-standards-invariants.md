kind: ticket
status: done
area: tooling
branch: feat/standards-invariants
parent: T-20261217-standards-as-checks
blocked-by:

# Standards Slice 2: model invariant verifier and seeded property tests

## Context

Slice 0 inventoried scattered model and edit rules enforced only by
behaviour/hostile tests. Add one executable invariant verifier plus
deterministic model-based property tests so the rules fail in one place.

## Acceptance

- [x] A single `Document`/`Project` invariant verifier encodes the model rules
  from `AGENTS.md` and `docs/pitfalls/**`: clips clamped to media, exact
  time/frame/speed spans, track-as-sequence contiguity, transitions sides
  contiguous at one rate, no adjacent gaps, per-sequence playhead cursor,
  sync ripple invariants and reference integrity.
- [x] Verifier runs in tests and on apply/save (`debug_assert` or checked
  path), and an optional `nile verify`/serve validation entry point is chosen
  and documented.
- [x] Hand-rolled deterministic seeded edit-sequence tests (no new runtime
  dependency) over `Document`/actions assert the verifier after every op and
  undo/redo round-trip state; failure prints seed + op log.
- [x] Coverage includes playhead anchoring/no-op, clamping, gap ripple, speed
  retime, transition trims/blends, sequence sync/overlay/audio local edits and
  range delete/lift; seeded violations fail the verifier.
- [x] Registry entries move to `enforced` with verifier/test citations; full
  gate passes.

## Plan

- Add invariant verifier in `nle-core::document`/`project` using checked exact
  arithmetic; split decide/apply remains testable without mpv/ffmpeg.
- Add a deterministic xorshift/LCG generator and action-sequence runner under
  tests or feature-gated test support; reuse existing fixtures/actions.
- Wire into `scripts/check.sh` via normal tests; record seed/op log on failure
  and turn minimized failures into fixed regression tests.
- Update `docs/standards.toml` and trim redundant rules only after guards land.

## Outcome

Added `Project::invariants()` / `Document::invariants()` (`InvariantError`) in
`crates/nle-core/src/project/invariants.rs`: structural/reference checks
through `Project::validate`, media clamps through `check_source_bounds`, no
adjacent gaps, transition-side continuity/rates/asset matching/effects
(except keyed effects, which `sync_effect_sides` refuses beside blends), and
each sequence's playhead within `0..=last_frame`. `History::apply` debug-asserts
the edit-time subset unconditionally (using `validate_without_annotations`
when annotations are deferred; playhead excluded while a stale cursor waits
for the front-end clamp), `Document::save` debug-asserts the full verifier,
and `Document::edit_actions` debug-asserts the edit-time subset. Chosen entry point: public verifier +
tests/debug assertions; no new CLI/serve command in this slice.

Added `crates/nle-core/src/document/tests/invariants.rs` with a hand-rolled
LCG seeded generator over five seeds × 120 actions (split/trim/extend/delete
range/gap/speed/transition/text/effect/track sync+mute/audio-track edits)
asserting invariants after every edit and exact undo/redo round-trip state;
failures print seed, action and op log. Added fixed cases for no-op playhead,
seek clamp, speed duration/ripple, exact gap ripple on overlay + audio, sync
off opt-out, overlay locality, range lift, clip↔clip transition + retime, and
a deferred-annotation apply still checking invariants. Seeded verifier
violations distinguish media bounds, adjacent gaps, transition asset/rate/
contiguity/black-side/orphan/effects mismatches and playhead bounds. `serve`
ownership fixture made valid (one gap + one clip instead of adjacent gaps).
Promoted nine registry entries to `enforced` citing the invariants tests plus
the existing focused tests for each rule family.

Review fixes (F02.1–F02.8): deferred edits check invariants; transition sides
require matching clips unless black-sided (or moved contiguously across a gap)
and compare static effects; clip↔clip/retime/deferred/sync-off cases added;
gap ripple and lift assertions tightened; citations corrected; transition
side checks distinguish each failure; `Document::invariants()` inherent method
added. Follow-up: serve extreme-rate fixture made invariant-valid so
`History::apply` stays unconditional; cross-gap clip matching only accepts the
nearest clip across gaps when the other side touches its clip; keyed effects
skip only keyed comparisons (static drift still fails).

Verification: `cargo test -p nle-core --lib` (987 passed), ownership/actions
serve tests, `scripts/standards.sh` (426 rules, 51 enforced on the rebased
main tree), and full `scripts/check.sh` (`4106 passed, 0 failed, 0 ignored`:
3295 default + 811 headless; demo passed; project v30/history v33). Review
findings F02.1–F02.12 closed on the branch.
