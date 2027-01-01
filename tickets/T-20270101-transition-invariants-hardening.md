kind: ticket
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Harden transition invariants, side-match helpers and History::apply release gate

## Context
A deep review of `crates/nle-core/src/edit/` and `crates/nle-core/src/project/invariants.rs`
surfaced four closely related invariant gaps:
1. `History::apply` (`crates/nle-core/src/edit/history/apply.rs:497, 555, 588, 612`)
   gates rollback on `project.validate()`, while `project.invariants_for_edit()`
   only runs inside `debug_assert!`. In `--release` builds, an edit bug can push
   an invariant-violating state onto the undo stack and fail only later at
   `Document::save`.
2. `trim_blend_out_sides` / `trim_blend_in_sides`
   (`crates/nle-core/src/edit/trim/blend.rs:212-349`) do not check neighbor
   `asset`, source contiguity, or rate — contradicting `trim_blend_on`'s doc
   comment (`:143-145`) — and omit `ensure_blend_fits`. Across the codebase,
   "does this transition side match its clip?" is re-implemented six slightly
   different ways (`invariants.rs`, `trim/absorb.rs`, `effects.rs`,
   `transitions.rs`, `clip/delete.rs`, `trim/blend.rs`).
3. `clamp_transition_side` (`crates/nle-core/src/edit/clamp.rs:62-132`) clamps
   `target_span` down to `d` when media is shorter than `target_span` (or hits
   both `0` and `d`), which silently changes `(new_out - new_in) / new_dur` away
   from the neighbor clip's `speed`.
4. `crates/nle-core/src/project/invariants.rs:310-315` uses `std::ptr::eq` in
   `neighbour_index_in` to rediscover an index `check_transition` already holds
   (`si`), and lines `251-253` (`if other_black { return Ok(()); }`) are
   unreachable after `check_transition_owner` + line `235`.

## Acceptance
- [ ] `History::apply` (both single-track and multi-track branches) runs
      `project.invariants_for_edit()` before pushing to history and rolls back
      with a typed error on failure in both debug and release builds.
- [ ] One shared transition-side match helper (e.g., on `TransitionSource`)
      replaces the duplicated neighbor-match checks in `project/invariants.rs`,
      `edit/trim/absorb.rs`, `edit/trim/blend.rs`, `edit/transitions.rs`,
      `edit/effects.rs`, and `edit/clip/delete.rs`; `trim_blend_on` verifies
      matching handles and calls `ensure_blend_fits`.
- [ ] `clamp_transition_side` returns `SideClamp::Outside` (or shrinks duration
      consistently without rate drift) whenever media bounds cannot preserve the
      side's rate; unit tests in `crates/nle-core/src/edit/tests/clamp.rs` cover
      this case.
- [ ] `project/invariants.rs` passes `neighbour_index: Option<usize>` directly
      (removing `neighbour_index_in`/`std::ptr::eq`) and drops the unreachable
      `if other_black` branch.
- [ ] Focused `nle-core` tests and `scripts/check.sh --quick` pass.

## Plan
- Add a canonical `TransitionSource::matches_clip` (with an explicit option or
  separate helper for static-effects equality) in `crates/nle-core/src/timeline/`.
- Wire it into `invariants.rs`, `trim/absorb.rs`, `trim/blend.rs`,
  `transitions.rs`, `effects.rs`, and `clip/delete.rs`, adding a regression test
  for `trim_blend_on` with a mismatched neighbor handle.
- Update `clamp_transition_side` so rate-breaking clamps return
  `SideClamp::Outside`, and verify `clamp_project` leaves `invariants()` passing.
- Promote `invariants_for_edit()` into `History::apply`'s rollback path (mapping
  `InvariantError` into `EditError`).
- Rust concept to highlight: **single source of truth for domain predicates**
  (preventing policy drift between planners, clampers, and the invariant
  verifier) and **making release builds enforce the same rollback contract as
  debug builds**.

## Outcome
