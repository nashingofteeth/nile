kind: ticket
status: active
area: tooling
branch: fix/audit-s03-edit
parent:
blocked-by:

# Fix S03 edit/gap/extend audit findings

## Context
The S03 edit audit found three open findings:
- F03.1: `absorb_outward_on` returns its batch without coalescing gaps, and
  `trim_or_absorb_head`/`trim_or_absorb_tail` narrow only the straddled gap
  fragment; an `e` overwrite into an adjacent-gap region leaves two adjacent
  `Gap` segments and panics `History::apply` on the invariant.
- F03.2: model `trim_in`/`trim_out`/`trim_in_ripple`/`trim_out_ripple`
  (via `trim_in_at_on`/`trim_out_at_on`) lack a `Segment::Transition` arm, so a
  playhead inside a blend falls through to the gap path and returns `NoGap`
  instead of moving the blend like `trim_at_on`/`dispatch_edge`.
- F03.3: extend-mode arming treats an internal seam of an adjacent-gap region
  as a `GapHead`/`GapTail` on one fragment, while commit ops use region
  semantics only partially: gap head/tail moves and opposite-end deletes
  address the fragment rather than the whole region.

Also noted for S03: `Action::Extend` for a clip beside a blend recomputes
`armed_edge` from the raw clip edge instead of the `resolve_armed` blend hop;
record as deferred if it does not fall out of the region fix.

## Acceptance
- [x] F03.1: absorbing either side into an adjacent-gap region leaves one
      folded gap with valid invariants; guard
      `absorb_into_adjacent_gap_region_folds` in
      `crates/nle-core/src/edit/tests/gap_trim.rs`.
- [x] F03.2: all four model edge trims through a blend move/shrink it like
      `trim_at_on`; guard `model_trim_in_and_out_through_blend_move_it` in
      `crates/nle-core/src/edit/tests/blend_trim.rs`.
- [x] F03.3: gap region arming/planning/trim/delete uses region bounds as one
      gap; guard `extend_seam_on_adjacent_gap_region_uses_region_bounds` in
      `crates/nle-core/src/edit/tests/gap_trim.rs` plus relevant TUI
      `extend_sides.rs` coverage.
- [x] Docs/notes updated with the behavior and the deferred extend-beside-blend
      issue recorded; focused core/TUI tests and full `nle-core` lib pass.

## Plan
- Coalesce the `absorb_outward_on` batch before planning so both head and tail
  overwrites fold the adjacent-gap region into one gap.
- Dispatch `Segment::Transition` in `trim_in_at_on`/`trim_out_at_on` to the
  shared `trim_blend_on` helper, preserving clip/text/adjustment/gap paths.
- Centralize adjacent-gap region bounds for extend: `gap_span`, arming,
  plan bounds, gap head/tail moves, adjacent-gap grow routing, and gap
  opposite-end delete treat adjacent `Gap` segments as one region. Skip
  internal gap seams as armable boundaries and canonicalize gap armed indices
  to the region start.
- Rust concept: exhausted `match` arms keep the transition behavior on one
  path, and a region helper makes the "adjacent gaps are one gap" invariant
  explicit at the boundary instead of leaving fragment-specific arithmetic.

## Outcome
Pending.
