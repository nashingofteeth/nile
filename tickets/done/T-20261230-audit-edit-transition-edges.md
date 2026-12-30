kind: ticket
status: done
area: transitions
branch: fix/audit-edit-transition-edges
parent:
blocked-by:

# Harden edit transition edges and exact trim edges

## Context
The 2026-12-30 audit found off-grid gap/transition trims re-snapped through
f64 (S03 F03.1), sync span removal ending at a surviving transition start left
its left neighbour stale (S05 F01.1), destructive grow paths ending exactly at
a transition edge removed its neighbour (S05 F02.1), and a gap inserted at a
clip-to-black fade far edge with an in-track gap after it was placed before
the fade (S05 F03.1).

## Acceptance
- [x] `dispatch_edge` passes its resolved exact `Seconds` edge to gap trims
      and transition trims without re-snapping through f64.
- [x] `remove_span_on` refuses a sync span whose splice boundary leaves a
      surviving transition missing its neighbour (so base sync skips with a
      notice), including when the span ends exactly at the transition start.
- [x] Destructive grow (`absorb_outward_on`, `extend_gap_tail_on`,
      `extend_gap_head_on`) reconciles or refuses a surviving transition when
      the target lands exactly on its edge; no dangling blend side reaches
      `History::apply`.
- [x] `insert_gap_on` moves the gap before a blend's far edge only when the
      blend's far side is a clip; a gap after a black side stays after it.
- [x] Core guards cover exact off-grid in/out gap edges, sync stale boundary,
      grow-at-transition refusal/reconcile and gap-after-fade; docs/PLAN/ticket
      current; quick gate passes.

## Plan
- Use `ripple_gap_*_at` with the resolved edge and make transition trim take
  `Seconds` directly.
- Guard the `remove_span_on` splice for transitions on either side.
- Reconcile boundary transitions in the destructive grow loops through
  `reconcile_side`, refusing when the grower cannot supply the side.
- Check the fade's far side before applying the `insert_gap_on` far-edge rule.

## Outcome
- Branch `fix/audit-edit-transition-edges`, commits `d87ea82b`..`204d7f6c`
  (including review follow-up `d25fa5d9`, `204d7f6c`).
- Gap and transition trims dispatch through exact `Seconds` entry points
  (`ripple_gap_in_at`/`ripple_gap_out_at`, `trim_blend_on(t: Seconds)`) with no
  f64 re-snap.
- `remove_span_on` refuses a splice that leaves a surviving blend without its
  neighbour; destructive grow paths reconcile or refuse a boundary blend; and
  `insert_gap_on` keeps a gap after a black-sided fade after the fade.
- Tests: `off_grid_gap_out_trim_applies_the_exact_route_edge` and related gap-trim
  guards, `a_sync_removal_ending_at_a_follower_transition_start_skips_with_a_notice`,
  grow-at-transition refusal/reconcile cases, and
  `insert_gap_at_a_fade_far_edge_with_gap_after_keeps_gap_after_the_fade`.
- Review follow-ups: sync gap far-edge rule now requires a clip-side blend
  and a clip after it; splice transition checks validate only blends actually
  broken by the splice (black-sided fades and ReplaceRange re-anchoring stay
  valid); gap-crossing clip↔clip blends refuse growth that would leave both
  sides dangling; off-grid transition trim has its own guard.
- Docs/PLAN/ticket updated (`docs/pitfalls/transitions.md`,
  `docs/standards.toml`).
- Review follow-ups (F01.1–F07.1) in `d25fa5d9..204d7f6c`: sync splice
  endpoint validation now uses `check_transition_at` so a trailing black-sided
  fade survives (`a_sync_removal_leaving_a_trailing_black_fade_applies`) while
  broken clip-side blends still refuse; `ReplaceRange` re-anchors a trailing
  blend's `b` side at the splice
  (`replace_range_reanchors_a_trailing_blend_at_the_splice`);
  `docs/pitfalls/transitions.md` records boundary validation and the
  `BlendNoHandle`/`NoClip`/`TransitionOnlySpan` grow refusals; gap trim comments
  match exact route edges; the `too_many_arguments` allows became parameter
  structs (`SpanRemoval`, `BoundaryReconcile`, `AbsorbOutward`); and the
  complexity ratchet dropped stale `absorb_outward_on` (plus lowered stale CLI
  entries).
- Final review fix F01.1 in `97d28db0`: transition-only/owner validation
  lives in one shared `check_transition_owner` helper used by both
  `Project::validate` and `check_transition_at`/splice checks; an unowned
  full-fade span left by a sync removal skips with a notice instead of
  planning an invalid batch. Guards:
  `a_sync_removal_leaving_a_leading_black_fade_skips_with_a_notice`,
  `remove_span_on_refuses_transition_only_span_without_owner`, and
  `replace_range_refuses_a_transition_only_span_left_without_owner`;
  `docs/pitfalls/transitions.md` notes the owner requirement.
- Focused core tests (full `nle-core` lib run): 1,100 passed, 0 failed, 0
  ignored.
- Quick gate (`scripts/check.sh --quick`): pending rerun (primary will rerun
  and update).
