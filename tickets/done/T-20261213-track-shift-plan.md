kind: ticket
status: done
area: sequences
branch: feat/track-shift-plan
parent:
blocked-by:

# Share one structural `track_shift` plan across base edits

## Context

`crates/nle-core/src/action/run/sync.rs::track_shift` derives the follower
shift by matching the base track's old and new segment prefixes and suffixes.
That inference cannot name the change point when a blend restores a borrowed
handle, and a split inside a clip can leave a byte-identical suffix. Callers
therefore pass hand-derived hints: `delete_span` in `run/ops.rs` and the
`growth_at` fallback in `run/sync.rs`; the edge-blend case is explained in
`docs/pitfalls/transitions.md`. Each new base edit has to remember the right
hint, and a missed hint silently shifts the followers at the wrong boundary.

The end state is one structural plan, computed from the edit's own before and
after (the change start, signed delta and growth/shrink), shared by every
base-track edit.

## Acceptance

- [x] The sync span comes from the structural edit, not a suffix match; no
      caller passes a raw `growth_at` or `delete_span` hint.
- [x] A base edit whose suffix is unchanged but whose change point differs
      (split inside a clip, edge blend, gap absorbed before a blend) ripples
      followers at the real boundary.
- [x] `crates/nle-core/src/action/tests/run/sync.rs` pins the ambiguous cases
      as units; a `behaviour_*` battery proves split, trim, paste and
      `DeleteRange --lift` across two tracks.
- [x] `docs/pitfalls/sequences.md` names the single planner; the AGENTS sync
      bullet (currently `apply_synced`/`plan_sync`/`next_clip_id`) points at
      it, and `docs/pitfalls/transitions.md` has no stale fallback hint
      (confirmed already absent in the base).

## Plan

- Replace the prefix/suffix inference with a typed
  `SyncPlan { start: Seconds, delta: Seconds }` built where the base edit is
  planned, before the batch is applied.
- Seed the follower ids from the batch's `next_clip_id` as `plan_sync` does
  today, so growth and shrink keep one id source.
- Keep the decide/apply split: the plan is a value, so tests exercise it
  without a `History` or register.
- Teach: a typed plan makes the ambiguous inference unrepresentable; the
  `Result<Option<SyncPlan>>` return keeps "no length change" explicit.

## Outcome

Implemented on `feat/track-shift-plan` (not merged/pushed). `edit::SyncPlan
{ start, delta }` is now the one structural timeline plan:
`Result<Option<SyncPlan>>` returns `None` for length-preserving edits, and
`SyncPlan::between` compares before/after
tracks by material/source mapping (clip ids ignored, partial split matches,
checked ends) to locate the changed old region. `Batch` carries its plan and
the post-clamp `next_clip_id`; `edit::planned`/`planned_removal` build both
while the edit is planned, and a trim's shrink keeps its addressed span for
the front/tail gap ambiguity. The action sync planner only expands the plan
onto synced tracks; `track_shift`, `growth_at`/`shrink_span` parameters,
`apply_synced_with_span`, `ops::delete_span`, `TrimPlan` and the `_on_plan`
edit APIs are gone.

Unit tests pin the unrepresentable track end, a split inside a clip with a
byte-identical suffix, an edge-fade delete span, a far-edge gap insert
against a preceding gap/blend, and a stale-handle leave-gap delete that
shortens the base beside a transition. `behaviour_sync` covers split, ripple
paste and range lift alongside the existing two-track trims/toggles. The sequences
pitfall names the single planner, the transitions note has no stale fallback
hint, and the approved AGENTS sync bullet names `edit::SyncPlan` →
`apply_synced`; the registry rule and guard list carry the behaviour test.

Review F01.1 fixed: `delete_segment_leaving_gap` now routes both plain and
transition-removing batches through `planned`, so a leave-gap delete that
drops a stale-handle blend still ripples followers and markers; the public
gap-ripple helpers also plan their own batches. Regression test:
`action/tests/run/sync_stale.rs::a_stale_handle_leave_gap_delete_ripples_the_follower`.
Review F02.1 fixed: `ripple_gap_in_on` uses `planned_removal` with the gap
head start and `ripple_gap_out_on` with the out-edge start, while
`extend_gap_head_on` returns the already-planned batch without re-planning;
regression tests assert the head split for an inward extend plus the unit
`SyncPlan` starts. Review F03.1 fixed: `delete_segment_leaving_gap` records
the stale transition span that actually disappears (including the
stale-left/restored-right two-transition case) and passes it to
`planned_removal`; regression test
`action/tests/run/sync_stale.rs::a_stale_left_restored_right_leave_gap_delete_removes_the_stale_transition_span`.

Verification: `CHECK_SKIP_INSTALL=1 ./scripts/check.sh` passed all
budgets/standards/docs/version/ticket checks, 17 visual sidecar tests, 47
scripts tests, clippy default+headless, rustdoc, **4,260 tests** (3,403
default + 857 headless; 0 failed/ignored), release build and demo. Local
shellcheck is not installed and skipped; CI sets the strict check.
