kind: ticket
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Align right-only linked audio transition gaps

## Context
Linked transition add/edit gap-compensates non-video members. For a right-only
audio member (no linked left audio on that track), `blend_audio` inserts or
grows the gap before the clip by the blend duration, so the audio clip start
moves to seam + blend while the linked video peer stays at the seam; a later
transition retime already refuses (`linked clip #N is not beside the blend`).
`T-20261227-linked-speed-gap` now refuses that misaligned layout with
`LinkGroup` instead of shifting the offset again, both when a gap existed and
when add inserted one before contiguous audio clips. Left-only pre-existing
gaps and two-sided linked audio are reconciled.

## Acceptance
- [ ] Right-only clip-clip linked audio transitions place the compensation gap
      over the blend span with the audio clip start aligned to the linked video
      peer, preserving any pre-existing gap portion.
- [ ] Transition retime and speed changes keep the right audio clip aligned
      with its video peer and adjust trims/gaps from the blend duration; speed
      refusal for the old misaligned layout can then be replaced by the
      success guard.
- [ ] Core and CLI tests cover add, retime and speed with a pre-existing and
      absent adjacent gap; docs/guard lists/PLAN/ticket updated.

## Plan
- Rework `action/run/linked/blend_audio.rs` add/edit for `(None, Some(right))`
  so compensation occupies the transition span before the clip instead of
  shifting the clip after the seam; decide the no-gap/touching-neighbour case
  explicitly (insert/trim or refuse) rather than growing the gap past the seam.
- Keep the transition-owned source span as the single source of truth and
  derive both sides' clip edges from the new duration; add guards in
  `crates/nle-core/src/action/tests/run/linked_transition.rs`.
