kind: ticket
status: active
area: transitions
branch: fix/unlinked-speed-linked-transition
parent:
blocked-by:

# Speed on an unlinked clip beside a linked transition

## Context
`T-20261227-linked-speed-gap` reconciled transition audio compensation when the
addressed speed clip belonged to a link group. When an unlinked clip is beside
a transition whose other side belongs to a linked group, ordinary
`edit::set_speed_on` retimes the transition side/duration and reclaims the
neighbour handle, but the linked audio compensation trims/gap on the surviving
side are not reconciled, so the linked video/audio pair drifts.

## Acceptance
- [x] `SetSpeed` on an unlinked clip beside a clip-left/black-left transition
      touching a linked peer reconciles the linked audio compensation clip
      trims and gap from the transition's old/new duration and post-speed audio
      rate, for both left-linked and right-linked surviving sides, while
      keeping the unlinked speed path unchanged when no linked transition is
      touched.
- [x] Missing/mismatched linked compensation layouts or mixed/missing peer
      transitions refuse with `LinkGroup` before applying; one undo entry;
      current-rate stays a no-op.
- [x] Core tests cover unlinked left clip speed with linked right video+audio
      (clip-left gap unchanged), unlinked right clip speed with linked left
      video+audio (gap delta), black-left/edge cases and refusals; CLI behavior
      test covers export alignment; docs/standards/PLAN/ticket current; full
      gate passes.

## Plan
- Add a pre/post speed reconciliation plan for any transition adjacent to the
  addressed unlinked clip that touches a linked clip on its other side: clone
  the project, apply ordinary `set_speed_on`, run the existing
  `speed_audio::reconcile_after_speed` on the affected transition ids, and
  emit one `LinkedPlan` diff when audio/peer tracks change; fall back to the
  ordinary path when no linked transition is affected.
- Reuse `speed_audio`'s rational old/new trim/gap math; compute right-only gap
  deltas from the post transition end (new end - old end) so unlinked-left
  retimes moving the transition end shift the linked audio clip with it, while
  left/shared gaps keep the blend-duration delta. Rust concept: keep one
  transition-owned span as the source of truth and preflight on a cloned
  project before one diff/undo entry.
