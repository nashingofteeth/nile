kind: ticket
status: done
area: transitions
branch: fix/linked-speed-gap
parent:
blocked-by:

# Linked speed changes beside a transition audio gap

## Context
Linked transition add/edit inserts a compensation gap on non-video members and
trims their side source spans. `SetSpeed` fans out to every linked member, so a
video member retimes its adjacent transition sides/durations and a neighbour
clip while the audio member changes speed/handles independently; the audio
trim/gap can drift from the retimed video blend and neighbour. This was
deferred from the linked-transitions slice.

## Acceptance
- [x] After `SetSpeed` on a linked clip beside a transition (video+audio or
      multi-cam), every audio compensation clip and gap matches the retimed
      video transition: left audio tail trim from old/new transition duration
      and speed, right audio head trim likewise, and gaps shift by the
      transition duration delta; this also repairs a linked neighbour whose
      head/tail was reclaimed by the retimed blend.
- [x] Compatible multi-cam video members and audio tracks stay aligned after
      speed changes; missing/mismatched audio compensation layout refuses with
      `LinkGroup` before applying, and setting the current speed stays a
      no-op/one history entry. Ordinary unlinked speed paths are unchanged.
- [x] Core tests cover linked speed shrink/expansion around a transition and
      neighbour reclaim; CLI behaviour test proves export alignment/proxy
      stays valid; docs/standards/PLAN/ticket current; full gate passes.

## Plan
- New `action/run/linked/speed_audio.rs` post-pass: collect transition ids
  adjacent to retimed linked video members from the pre-edit project; for each
  transition compare old/new duration and side link groups, compute each audio
  member's full source bounds from the old clip and old transition duration,
  re-trim tail/head using the new transition duration and post-speed clip
  speed, and adjust the adjacent compensation gap by the duration delta.
  Refuse disagreements/missing gaps with `LinkGroup`.
- `linked::speed_plan` applies per-member `set_speed_on` batches to a clone,
  runs the reconciliation pass, and emits one `LinkedPlan` diff via the shared
  post-plan helper; `skip_sync` covers all touched linked/reconciled tracks so
  base sync runs once. Rust concept: keep the transition's owned span as the
  single source of truth and derive audio trims from exact rational old/new
  spans instead of positional replay.

## Outcome
- Branch `fix/linked-speed-gap`, commit `7c73499b` plus this close.
- `action/run/linked/speed_audio.rs` collects transition ids adjacent to
  retimed linked video members from the pre-edit project, deduplicates
  multi-cam peer transitions by link sides and old duration, and derives each
  audio compensation clip's new head/tail edge from the old clip bounds plus
  old/new transition duration and post-speed clip rate. Adjacent compensation
  gaps move by the transition duration delta (including a reclaimed neighbour
  handle); missing/conflicting layouts refuse with `LinkGroup` before apply.
- `linked::speed_plan` runs per-member `set_speed_on` batches on a clone,
  reconciles the audio layout, and emits one post-diff `LinkedPlan` so base
  sync and undo remain one entry; unlinked speed paths are unchanged.
- Rust concept: treat the transition's owned source span as the source of
  truth and recompute audio edges from exact rational old/new spans rather
  than replaying positional trims.
- Tests: core `linked_speed_reconciles_transition_gap_and_neighbour_audio`
  (long blend shrink, multi-cam dedup, audio/video edge and end alignment,
  one undo), slowdown/right-side slope and neighbour reclaim
  (`linked_speed_reconciles_slowdown_and_right_side_transition_gap`),
  current-rate no-op, owned fade beside a linked clip, missing/mismatched
  audio gap refusal, missing peer video transition refusal and an unlinked
  speed regression; CLI `linked_speed_reconciles_transition_audio_gap_and_exports`
  (show fields, repeated speed no-op, export duration/pixels, transition
  proxy presence, undo). Docs (`sequences`, `transitions`), rule
  `PITFALLS.sequences.043` and PLAN updated.
- Review follow-up: affected transitions only collect when the linked video
  member actually owns that side (`owner: None` and matching asset/source),
  so an unrelated full-clip fade is ignored; pre-edit audio layout checks
  require clips at the seam and gaps equal to the old transition duration;
  multi-cam peer transitions are validated before applying; slowdown,
  right-side, no-op, mismatch/owned-fade and unlinked tests added.
- Full gate: 4,869 passed, 0 failed, 0 ignored (3,879 default + 990 headless),
  release build and demo pass; docs gate passes after this close.
- Review follow-up (`9da5f4cb`) full gate: 4,875 passed, 0 failed, 0 ignored
  (3,885 default + 990 headless), release build and demo pass; docs gate
  passes after this update.
- Second review follow-up (`1b7d2e53`): gap validation allows a pre-existing
  audio gap larger than the transition (blend duration accumulates into it;
  the guard only refuses gaps shorter than the old transition), with a left
  one-sided pre-existing-gap speed regression test; the new `linked_speed.rs`
  guard file is registered in `PITFALLS.sequences.043` and both pitfalls guard
  lists. Full gate: 4,877 passed, 0 failed, 0 ignored (3,887 default + 990
  headless), release build and demo pass; docs gate passes after this update.
- Third review follow-up (`d7798378`): the relaxed right-side seam check let
  speed move a right-only clip whose add layout already sits past the seam
  (add shifts it by the blend duration). Speed now requires right audio clips
  at the seam again and refuses that layout with `LinkGroup` without editing;
  the underlying right-only add/edit alignment is filed as
  `T-20261227-linked-right-audio-gap`. Full gate: 4,877 passed, 0 failed, 0
  ignored (3,887 default + 990 headless), release build and demo pass; docs
  gate passes after this update.
- Fourth review follow-up (`2410b54f`): added the right-only refusal guard for
  contiguous audio clips where add inserts a gap before the clip, and corrected
  the deferred-ticket/residual wording to cover both with and without a
  pre-existing gap. Full gate: 4,878 passed, 0 failed, 0 ignored (3,888 default
  + 990 headless), release build and demo pass; docs gate passes after this
  update.
- Residual risk: speed changes on an unlinked clip beside a linked transition
  still use the ordinary single-track path (linked audio on the surviving side
  is only reconciled when the addressed group is linked). Right-only linked
  audio transitions (with or without an existing adjacent gap) need the
  deferred ticket `T-20261227-linked-right-audio-gap` before speed can
  reconcile them; both layouts currently refuse with `LinkGroup`.
