kind: ticket
status: proposed
area: sequences
branch:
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

- [ ] The sync span comes from the structural edit, not a suffix match; no
      caller passes a raw `growth_at` or `delete_span` hint.
- [ ] A base edit whose suffix is unchanged but whose change point differs
      (split inside a clip, edge blend, gap absorbed before a blend) ripples
      followers at the real boundary.
- [ ] `crates/nle-core/src/action/tests/run/sync.rs` pins the ambiguous cases
      as units; a `behaviour_*` battery proves split, trim, paste and
      `DeleteRange --lift` across two tracks.
- [ ] `docs/pitfalls/sequences.md` names the single planner; the AGENTS sync
      bullet (currently `apply_synced`/`plan_sync`/`next_clip_id`) points at
      it, and `docs/pitfalls/transitions.md` drops the fallback hint.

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
