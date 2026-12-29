kind: ticket
status: active
area: transitions
branch: fix/unlinked-multicam-speed
parent:
blocked-by:

# Unlinked speed beside a multi-cam linked transition

## Context
`T-20261227-unlinked-speed-linked-transition` reconciles linked audio when an
unlinked clip is sped beside a transition touching a linked side, but only the
addressed track's transition is retimed; when the linked side spans multiple
linked video peer tracks the peer transitions keep the old duration/start and
the layout check refuses with `LinkGroup`. Let unlinked speed retime those
linked video peer transitions and reconcile linked audio consistently.

## Acceptance
- [x] `SetSpeed` on an unlinked right clip beside a multi-cam left-linked
      transition retimes every linked video peer transition to the same
      duration/start and keeps linked video/audio handles, gaps and track ends
      aligned; current-rate no-op and one undo entry.
- [x] Missing/mismatched peer transitions or audio layouts still refuse with
      `LinkGroup` before applying; single-video-track and all existing linked
      speed paths remain unchanged.
- [x] Core tests cover multi-cam left-linked transition with unlinked right
      clip speed/retime(s), current-rate no-op and refusals; CLI behavior test
      covers export alignment; docs/standards/PLAN/ticket current; full gate
      passes.

## Plan
- Moved linked/unlinked speed planning into `action/run/linked/speed.rs`. In
  the unlinked path, collect each participating transition's peer targets from
  `peer_transitions`; after ordinary `set_speed_on` on the clone, retime each
  peer transition to the addressed transition's new duration via
  `edit::edit_transition_on` (keeping its kind), before `speed_audio`
  reconciliation and one post-diff `LinkedPlan`.
- Keep transition-owned spans as the source of truth; preflight on the clone so
  missing/conflicting layouts still fail before mutation.
