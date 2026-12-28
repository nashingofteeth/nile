kind: ticket
status: active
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
