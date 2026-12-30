kind: ticket
status: done
area: transitions
branch: fix/audit-keyed-rationals
parent:
blocked-by:

# Checked rational arithmetic for keyed effects

## Context
The 2026-12-30 audit found the same root cause across S01 F01.1, S06 F01.1,
S15 F15.1, S15 F15.2 and S17 F01.1: keyed-effect retime/scale and origin
shifting use unchecked `Ratio<i64>` arithmetic. A project that loads and
validates can therefore panic on `speed`, `split`, `trim`, or paste with a
keyed effect and an extreme valid speed/origin.

## Acceptance
- [x] `timeline/effects/keys.rs::retime_list`/`scale_list` and
      `timeline/effects.rs::shift_origin_if_keyed` (and their callers) use
      checked rational/time helpers and return typed `EditError` on overflow
      instead of panicking or wrapping.
- [x] Valid keyed retime/scale/trim/split/paste behavior is unchanged; extreme
      validated speed/origin inputs refuse without mutation and without panic.
- [x] Core and CLI hostile-project guards cover speed/split/trim/paste with
      extreme keyed origins/speeds; docs/standards/PLAN/ticket updated; full
      gate passes.

## Plan
- Inspect `effects/keys.rs`, `effects.rs`, `crop.rs` and `edit/speed.rs`
  callers; replace raw `Ratio` ops with checked helpers returning
  `Result`, propagating typed errors through `retime_crop_keys`/rebase paths.
- Add focused unit/hostile guards and CLI regressions for the audit repros.

## Outcome
- Branch `fix/audit-keyed-rationals`, feature commits `327fd374` and
  `53d85b65` plus this review-follow-up close.
- `timeline/effects/keys.rs::retime_list`/`scale_list` now use checked
  rational helpers and stage every key plus the origin before mutating;
  `Effect::shift_origin_if_keyed`, `Effect::retime_keys`/`scale_keys`,
  `Clip::rebase_crop_keys`/`retime_crop_keys`/`scale_crop_keys` and
  `AdjustmentSegment::shift_key_origins`/`trimmed`/`split_right_at` return
  typed `EditError::TooLong` refusals on overflow. Callers in core edits,
  linked range splits, proxy slicing, preview stills/stream and OTIO baking
  propagate the refusal instead of panicking. Also corrected the keyed-retime
  doc sign (S06 F01.3) and used checked source arithmetic in
  `Clip::split_right_at`.
- Rust concept: `Result` + checked arithmetic makes invalid/hostile rational
  states return a typed refusal; staging clones before assignment keeps a
  refused mutation atomic.
- Tests: core `keyed_origin_and_retime_overflow_refuse_without_mutating`,
  `clip_keyed_operations_refuse_extreme_origin_overflow`,
  `set_speed_refuses_extreme_old_speed_with_keyed_effect_instead_of_panicking`,
  `split_trim_and_paste_refuse_overflowing_keyed_origin`; CLI
  `hostile_keyed_origin_refuses_split_trim_and_paste_without_panicking`,
  `hostile_keyed_clip_refuses_extreme_speed_without_panicking` and proxy
  `slice_tracks_refuses_keyed_origin_overflow`; review follow-ups
  `split_and_insert_refuse_extreme_speed_source_overflow`,
  `split_refuses_keyed_origin_past_timeline_limit`,
  `slice_tracks_refuses_extreme_speed_source_overflow`,
  `hostile_extreme_speed_refuses_split_gap_and_paste_without_panicking` and
  `hostile_extreme_speed_refuses_baked_otio_slicing_without_panicking`.
- Docs: `docs/pitfalls/crop-keyframes.md` records the checked keyed-arithmetic
  refusal.
- Full gate (`scripts/check.sh`): 4,929 passed, 0 failed, 0 ignored; docs,
  standards (433 rules), boundaries, tickets and release/demo checks pass.
- Review follow-ups: `Clip::split_left_at` and proxy `trim_segment` now use
  checked source-time arithmetic; `retime_list`/`scale_list` and
  `shift_origin_if_keyed` enforce the `±MAX_TIMELINE_SECONDS` origin bound; and
  the registry rule `PITFALLS.crop-keyframes.013`, pitfall guards, PLAN entry
  and hostile OTIO bake/CLI tests were added.
- Residual risk: other unchecked rational arithmetic outside keyed effects
  (e.g. some gap/delete duration additions and `FrameMode::Grid::time`) was
  deferred by the audit and remains for later slices.
