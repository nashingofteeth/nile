kind: ticket
status: done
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

## Outcome
- Branch `fix/unlinked-multicam-speed`, feature commit `d8c46925` plus this
  close.
- Speed planning moved into `action/run/linked/speed.rs`. The unlinked path
  collects `PeerTarget`s from `peer_transitions` along with affected transition
  ids; after applying ordinary `set_speed_on` on a clone it retimes each linked
  video peer transition to the addressed transition's new duration via
  `edit::edit_transition_on` (preserving its kind), then runs
  `speed_audio::reconcile_after_speed` and emits one post-diff `LinkedPlan`.
  Linked speed and unlinked speed with no linked transition keep their prior
  paths; current rate stays a no-op; missing/mismatched peers or audio layouts
  still refuse on the clone before any mutation.
- Rust concept: keep transition-owned spans and handles as the single source of
  truth, preflight peer retime/audio reconciliation on a cloned project, and
  commit one diff so video peers, linked audio trims/gaps and undo stay aligned.
- Tests: core `unlinked_right_speed_reconciles_multicam_left_linked_transition`
  (peer video transition duration/start, linked video/audio handles, gap,
  track ends, no-op, one undo) plus existing unlinked-left/right, mismatch and
  missing-peer guards; CLI
  `unlinked_speed_reconciles_multicam_linked_transition_and_exports` (show
  fields, export duration/pixels, undo). Docs (`sequences`, `transitions`),
  PLAN, active ticket and prior residual note updated.
- Full gate: 4,898 passed, 0 failed, 0 ignored (3,904 default + 994 headless),
  release build and demo pass; docs gate passes after this close.
- Residual risk: peer retiming assumes the linked transition side shape
  produced by linked mapping (linked clip side plus black/gap peer side);
  mismatched/missing peers still fail the existing peer/layout validation
  before mutation.
