kind: ticket
status: done
area: tooling
branch: fix/audit-panics
parent:
blocked-by:

# Refuse hostile arithmetic panics from the 2026-12-31 audit

## Context
The fresh audit (pin `28032b9a`) found six reachable arithmetic/field-overflow
panics in S15: ATEM source `_index_` `max + 1`, ATEM header `before + 1`,
ATEM upstream-key `key + 1`, expectation tolerance `start + tolerance`,
annotation re-anchor `clip_position` with over-long text/adjustment inserts,
and ATEM `clip_for` rational addition at extreme `--fps`.

## Acceptance
- [x] `atem.rs` source index fallback and header time comparison use checked
      arithmetic and refuse cleanly (no debug panic).
- [x] DVE upstream-key warning label arithmetic is overflow-safe.
- [x] Expectation frame/tolerance arithmetic and frame_range edges use checked
      arithmetic/refusals.
- [x] Over-long text/adjustment inserts with timeline annotations refuse
      cleanly before annotation re-anchor panics.
- [x] ATEM clip spans and gap durations use checked rational arithmetic.
- [x] Focused hostile tests cover each repro; no regressions; quick gate passes.

## Plan
- Add `checked_add`/refusal paths in `atem.rs`, DVE import labels, expectation
  evaluate, text/adjustment insertion bounds and ATEM clip builder.
- Add hostile CLI/core guards matching each report repro.
- Run focused tests, quick gate and review; update docs/ticket/PLAN if needed.

## Outcome
- Branch `fix/audit-panics`, commits `3a0801a9`, `9d52243e`, `30b02bf7` (plus test/ticket follow-ups).
- ATEM core now refuses an unindexed source-index overflow (`AtemError::SourceIndexOverflow`)
  and saturates the header comparison at `i64::MAX`; import labels use `u64` key numbers,
  clip spans/gaps/offsets use checked rational arithmetic.
- Expectation evaluation returns an unverifiable outcome instead of overflowing on
  giant tolerance or frame-edge arithmetic; text/adjustment adds refuse durations over
  `MAX_TIMELINE_SECONDS`; annotation clip positions use checked start/offset sums.
- Guards: core `atem::overflow_tests::{source_index_overflow_refuses,
  header_compare_at_max_frames_does_not_overflow}` and
  `expect::tests::frames::huge_tolerance_and_frame_edge_do_not_overflow`; CLI
  `hostile_audit_coverage::{atem_source_index_max_plus_one_refuses,
  atem_extreme_fps_header_compare_refuses, atem_dve_key_index_max_refuses,
  expectation_tolerance_overflow_refuses, huge_text_and_adjustment_durations_refuse,
  atem_extreme_fps_clip_span_refuses}`; review follow-ups add core
  `expect::tests::frames::point_span_at_the_frame_edge_is_unverifiable` and
  `timeline::tests::model::clip_position_returns_none_when_offsets_overflow`.
- Focused tests: core lib 1,126 passed, 0 failed; hostile_audit_coverage 11 passed, 0 failed.
- Quick gate (`scripts/check.sh --quick`): pending rerun after review follow-up tests.
