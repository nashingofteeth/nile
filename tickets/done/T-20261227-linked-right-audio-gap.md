kind: ticket
status: done
area: transitions
branch: fix/linked-right-audio-gap
parent:
blocked-by:

# Align right-only linked audio transition gaps

## Context
Linked transition add/edit gap-compensates non-video members. For a right-only
audio member (no linked left audio on that track), `blend_audio` used to insert
or grow the gap before the clip by the blend duration even at a clip-left seam,
moving the audio clip start to seam + blend while the linked video peer stayed
at the seam; a later transition retime refused (`linked clip #N is not beside
the blend`). `T-20261227-linked-speed-gap` had refused that misaligned layout
with `LinkGroup`. The clip-left seam now reuses the pre-existing gap that
covers the blend span (missing or short gaps refuse) so the right clip stays on
the seam, while black-left edge fades keep growing/inserting the gap and
shifting the clip with the video peer. Left-only pre-existing gaps and
two-sided linked audio stay reconciled.

## Acceptance
- [x] Right-only clip-left linked audio transitions keep the right clip on the
      linked video seam by reusing the existing gap covering the blend span;
      missing or too-short adjacent gaps refuse with `LinkGroup`.
- [x] Black-left right-only fades still grow the gap with the clip shifted to
      the transition edge; transition retime and speed keep the right audio
      clip aligned with its video peer, with clip-left gaps unchanged and
      black-left gaps tracking the blend delta.
- [x] Core and CLI tests cover add, retime, speed, export and refusal with a
      pre-existing, absent and short adjacent gap; docs/guard lists/PLAN/ticket
      updated.

## Plan
- Split `add_audio_track`/`edit_audio_track` right-only behavior on whether the
  seam's left side is black or a clip (`Seam.left_black`/`BlendTimes.left_black`):
  clip-left requires an existing gap covering the blend and leaves it alone;
  black-left keeps the existing gap grow/insert path.
- Carry `left_black` into speed reconciliation (`OrigTransition`) so clip-left
  right-only gaps stay fixed while black-left and shared/left gaps move by the
  blend duration delta; mirror the split in transition-restoration gap
  adjustments. Keep the transition-owned source span as the single source of
  truth and derive clip edges from the new duration.

## Outcome
- Branch `fix/linked-right-audio-gap`, feature commit `b71f4d28` plus this
  close.
- `Seam.left_black`/`BlendTimes.left_black` split right-only audio
  compensation: a clip-left seam trims the right clip head and reuses the
  adjacent gap (which must already cover the blend span) without growing or
  inserting one, so the audio clip stays on the linked video seam; missing or
  short gaps refuse with `LinkGroup` before any op. Black-left fades keep the
  grow/insert path so the gap tracks the blend and the clip shifts to the
  transition edge.
- `OrigTransition.left_black` splits speed reconciliation and transition
  restoration the same way: clip-left right-only gaps stay fixed while
  black-left and shared/left gaps move by the blend-duration delta; shared and
  left-only audio behavior is unchanged.
- Rust concept: derive timeline geometry from the transition-owned source span
  and the seam's left-side kind instead of positional gap replay; exact
  rational old/new spans drive both clip trims and gap deltas on a clone before
  one diff.
- Tests: core right-only add/retime/refusal and mixed/duplicate restoration
  guards (`linked_right_audio.rs`), speed with covering gap and black-left edge
  fade (`linked_speed.rs`), plus earlier left-only/shared speed regressions;
  CLI add/retime/speed/export alignment and missing/short gap refusal in
  `behaviour_linked_transitions.rs`. Docs (`sequences`, `transitions`), PLAN
  and ticket updated.
- Full gate: 4,884 passed, 0 failed, 0 ignored (3,892 default + 992 headless),
  release build and demo pass; docs gate passes after this close.
- Review follow-up (`3e3af20f`): mixed clip-left/black-left linked video peers
  now refuse on add/edit before any op; transition restoration dedups again by
  semantic left/right links + duration, refuses merged peers whose left seam
  shape/link conflicts, and rejects duplicate per-clip/side restore requests
  with conflicting gap adjustments. Added
  `linked_transition_refuses_mixed_left_black_peers` and noted the refusal in
  both pitfalls docs. Full gate: 4,885 passed, 0 failed, 0 ignored (3,893
  default + 992 headless), release build and demo pass; docs gate passes after
  this update.
- Second review follow-up (`1391f007`): split tests into
  `tests/run/linked_right_audio.rs` under the line cap, registered it in
  `PITFALLS.sequences.043` and both pitfalls guard lists, and added direct
  guards `linked_delete_refuses_mixed_left_peer_restoration` and
  `linked_delete_dedups_duplicate_right_audio_restore` for the restore
  hardening branches. Full gate: 4,887 passed, 0 failed, 0 ignored (3,895
  default + 992 headless), release build and demo pass; docs gate passes after
  this update.
- Third review follow-up (`8a0442d5`): duplicate per-clip/side restore
  requests now also compare restore duration and refuse conflicting layouts
  with `LinkGroup`; added
  `linked_delete_refuses_conflicting_duplicate_right_audio_restore` for the
  differing-gap-adjust arm. Full gate: 4,888 passed, 0 failed, 0 ignored
  (3,896 default + 992 headless), release build and demo pass; docs gate
  passes after this update.
- Fourth review follow-up (`b3cd5683`, fixture fix `2875bfe4`): exposed
  `restore_removed_transitions` to action tests under `cfg(test)` and added
  `linked_delete_refuses_duplicate_right_audio_restore_with_differing_duration`
  to directly guard the differing-duration duplicate-refusal arm; the fixture
  uses valid 2 s side spans/clip trims and asserts `Project::invariants`. Full
  gate on `2875bfe4`: 4,889 passed, 0 failed, 0 ignored (3,897 default + 992
  headless), release build and demo pass; docs gate passes after this update.
