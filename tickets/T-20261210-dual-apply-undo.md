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
- [ ] A dual apply records two history entries, in apply order.
- [ ] Two undos restore the pre-apply effect exactly; redo reapplies each.
- [ ] A `behaviour_*` test proves the pair, not a single merged step.
