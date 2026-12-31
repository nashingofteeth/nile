kind: ticket
status: done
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
- Branch `fix/audit-s03-edit`, commits `84c79cea..HEAD`: `84c79cea` (claim),
  `3e9fc378` (F03.1 absorb coalesce), `565fbdc0` (F03.2 model trims through
  a blend), `1b8c551e` (F03.3 extend gap-region semantics), `cefb719e` (ticket
  close), `3255bca7` (annotations standards test), `6df02c74` (quick gate),
  `0396f9e7` (S03 review guard fixes), `11b3a92a` (outcome update),
  `a074cbb0` (review-fix gate), plus this ticket correction.
- F03.1: `absorb_outward_on` now runs `coalesce_gaps_in_batch` before planning,
  so head and tail overwrites into an adjacent-gap region fold to one gap and
  keep valid invariants. Guard:
  `edit/tests/gap_trim.rs::absorb_into_adjacent_gap_region_folds` covers both
  directions over `[c7][gap1][gap1][c9]`.
- F03.2: `trim_in_at_on`/`trim_out_at_on` gained the `Segment::Transition` arm
  delegating to `trim_blend_on`, so `trim_in`/`trim_out` and their ripple forms
  move a blend like `trim_at_on` instead of falling through to `NoGap`. Guard:
  `edit/tests/blend_trim.rs::model_trim_in_and_out_through_blend_move_it`
  exercises all four entry points through a 1 s dissolve.
- F03.3: `gap_span`, `resolve_armed`, `plan_commit`, `armed_edge`, TUI
  `armed_on_side`/`plan_for_armed`/`flip_target`, `extend_gap_head_on`/
  `extend_gap_tail_on`, `extend_gap_ending_at` and gap `CommitKind::Delete`
  treat adjacent gaps as one region: internal seams are not armable, bounds
  use region start/end, head/tail moves resize the region, and delete removes
  the whole region. Guards:
  `edit/tests/gap_trim.rs::extend_seam_on_adjacent_gap_region_uses_region_bounds`
  and `tui/tests/extend_sides.rs::extend_adjacent_gap_region_uses_region_bounds`;
  existing core extend growth and TUI plan-bounds tests updated for region
  semantics/trim-through-blend behavior.
- Deferred S03 issue: `Action::Extend` for a clip beside a blend recomputes
  `armed_edge` from the raw clip edge instead of the `resolve_armed` blend hop
  (`crates/nle-core/src/action/run/mod.rs` Extend action); not fixed here
  because it is independent of the gap-region findings.
- Review fixes (`0396f9e7`): F01.1 strengthened
  `model_trim_in_and_out_through_blend_move_it` to assert direction-specific
  `c1.asset_out`/`c2.asset_in` and both transition side ranges for every
  `(out,ripple)` combination; F02.1 extended
  `extend_seam_on_adjacent_gap_region_uses_region_bounds` with non-ripple head
  and tail overwrites over `[clip][Gap1][Gap1][clip]`, asserting one folded
  gap, straddled clip trim, valid invariants and unchanged timeline end. The
  required guard file stayed under the line budget by moving the clamp-to-media
  transition test to `clamp.rs` and the transition undo test to
  `history/edits.rs`.
- Verification observed: focused core guards pass; full
  `cargo test -p nle-core --lib` 1,138 passed, 0 failed, 0 ignored; TUI
  `tui::tests::extend` filter 37 passed, 0 failed, 0 ignored;
  `cargo clippy -p nle-core -p nile --all-targets -- -D warnings` pass;
  `RUSTDOCFLAGS="-D warnings" cargo doc -p nle-core -p nile --no-deps` pass;
  `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
  `scripts/complexity-budget.sh`, `scripts/doc-budget.sh` (31 docs, 4,682
  lines), `scripts/standards.sh` (434 rules: 408 enforced, 0 enforceable, 0
  code-shape, 26 rationale), `scripts/standards-boundaries.sh`,
  `scripts/tickets.sh check` and `git diff --check` pass.
- Quick gate (`scripts/check.sh --quick`): 5,101 passed, 0 failed, 0 ignored.
