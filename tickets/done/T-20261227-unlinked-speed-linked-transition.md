kind: ticket
status: done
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
      (right-only clip-left gap follows the transition end), unlinked right clip
      speed with linked left video+audio (left gap tracks the blend delta),
      mismatched-layout and missing-peer refusals; existing black-left edge-fade
      linked-speed regression remains covered in `linked_speed.rs`; CLI behavior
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

## Outcome
- Branch `fix/unlinked-speed-linked-transition`, feature commit `6ef90d62` plus
  this close.
- `linked::speed_plan` now handles an unlinked addressed clip beside a
  participating transition that touches a linked side: it collects the
  affected transition ids (and any linked peer transition ids), validates peer
  transitions, applies the ordinary `set_speed_on` batch on a clone, runs
  `speed_audio::reconcile_after_speed`, and emits one post-diff `LinkedPlan`
  with touched/skip-sync tracks. Unlinked speed with no linked transition still
  returns `None` and uses the ordinary path unchanged.
- `speed_audio` records the post transition start/end: left/shared audio gaps
  keep the blend-duration delta while right-only gaps before the clip follow
  the transition end delta, so an unlinked-left retime moving the transition
  end shifts the linked right audio clip onto the video seam. Missing peers
  and mismatched audio layouts refuse `LinkGroup` before applying; current-rate
  remains a no-op and undo stays one entry.
- Rust concept: treat the transition-owned source span and timeline endpoints
  as the source of truth, derive audio trims/gap deltas from exact rational
  old/new spans on a cloned project, and emit one diff.
- Tests: core `linked_unlinked_speed.rs` (unlinked left beside right-linked
  clip-left gap, unlinked right beside left-linked gap delta, mismatch refusal,
  missing peer refusal) and CLI
  `unlinked_speed_reconciles_linked_transition_audio_gap_and_exports`
  (show fields, export duration/pixels, undo). Docs (`sequences`,
  `transitions`), `PITFALLS.sequences.043` guard list, PLAN and ticket updated.
- Full gate: 4,895 passed, 0 failed, 0 ignored (3,902 default + 993 headless),
  release build and demo pass; docs gate passes after this close.
- Residual risk: unlinked-clip speed beside a linked transition spanning
  multiple linked video peer tracks was refused by the layout/peer checks in
  this slice; later `T-20261228-unlinked-multicam-speed` retimes those peer
  video transitions and keeps linked audio reconciled.
