kind: ticket
status: active
area: crop-keyframes
branch: feat/dual-apply-undo
parent:
blocked-by:

# One undo per aspect on a dual apply

## Context
Applying two aspects at once (crop plus scale) still records one undo step.
A dual apply needs one undo per aspect; the effect model is
`docs/pitfalls/crop-keyframes.md`.

## Acceptance
- [x] A dual apply records two history entries, in apply order.
- [x] Two undos restore the pre-apply effect exactly; redo reapplies each.
- [x] A `behaviour_*` test proves the pair, not a single merged step.

## Outcome

No production change was needed: `Document::apply_intent_with_alternate`
already runs the primary then the alternate as separate work items, and
`apply_intent_inner` opens/closes a batch per item, so each aspect is its own
history entry. This slice pins that contract.

- `nle-core::document::tests::intent::a_dual_apply_records_one_undo_per_aspect`
  covers both shapes on one sequence: separate primary/alternate work, and one
  work batch carrying crop then scale. Depth is 2; undo peels the alternate’s
  scale, undo again removes the crop, and redo replays primary then alternate.
- `nle-cli::behaviour_intent::a_dual_apply_records_one_undo_per_aspect` drives
  `intent.propose` (crop primary, scale alternate on sequence 1), approve,
  `intent.apply`, then `history.list` depth 2, two `undo`s (1, 0) and two
  `redo`s (1, 2) over the wire.
- `docs/pitfalls/intents.md` and `docs/experts/clip.md` now state the
  one-entry-per-work rule and the separate-stack behavior for a dual-aspect
  intent.

Verified: both tests, both clippy gates, and the quick gate (**3,559 passed**,
2,895 default / 664 headless). A dual-aspect intent still keeps each aspect on
its own derived sequence’s stack, so undo reverses the active aspect; switch
sequences to reverse the other.
