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

No production change was needed: `Document::apply_intent_with_alternate` runs
the primary then the alternate as separate work items, and
`apply_intent_inner` opens/closes a batch per item, so each aspect is its own
history entry on its target sequence's stack. A **single** work batch with
several effects remains one entry by design (the intent invariant); the dual
case is the primary/alternate pair.

- `nle-core::document::tests::intent::a_dual_apply_records_one_undo_per_aspect`
  applies a crop primary and a scale alternate on one sequence, asserts the
  exact `[Crop, Scale]` vector, depth 2, undo peeling `Scale` then `Crop`, and
  redo replaying both in order.
- `a_work_batch_with_two_effects_is_one_entry` pins the other side: one work
  item carrying crop+scale is depth 1, and one undo removes both.
- `a_dual_aspect_apply_keeps_one_entry_per_sequence_stack` derives both
  sequences, asserts depth 1 each, and shows the primary's undo leaves the
  alternate's scale until the alternate stack is undone.
- `nle-cli::behaviour_intent::a_dual_apply_records_one_undo_per_aspect` drives
  `intent.propose` (crop primary, scale alternate on sequence 1), approve,
  `intent.apply`, then asserts `history.list` depth 2, the exact effect vector
  after apply, both undos (1, 0) and both redos (1, 2) over the wire.
- `docs/pitfalls/intents.md`, `docs/experts/clip.md` and the module docs now
  state the per-work rule, the single-batch invariant, and the separate-stack
  behavior for a dual-aspect intent.

Verified: the four model/protocol tests, both clippy gates, and the quick gate
(**3,561 passed**, 2,896 default / 665 headless). A dual-aspect intent keeps
each aspect on its own derived sequence's stack, so undo reverses the active
aspect; switch sequences to reverse the other.
