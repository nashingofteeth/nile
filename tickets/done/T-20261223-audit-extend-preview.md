kind: ticket
status: done
area: playhead
branch: fix/audit-extend-preview
parent:
blocked-by:

# Audit fix: exact rational extend-preview clock mapping

## Context

Audit pin `d74939b9` S06 F02.1: extend mode duplicated the timeline↔source
speed crossing in f64 outside the model helpers (`plan.rs` `source / speed`,
`session.rs` `(playhead - origin) * speed` and
`(target - preview_off) * preview_speed`, `tui/mod.rs`
`preview_off + t / preview_speed`), with no non-1× rational-rate preview
mapping guard. For non-binary rational rates the preview clock/seek can sit an
f64 ulp off the model's exact `Clip::source_at`/`timeline_offset_of` values.

## Acceptance

- [x] Extend plan/preview state/ExtendPreview store exact `Seconds` origin and
      rate; plan bounds and preview origin/length use exact rational
      timeline↔source arithmetic (no f64 `source / speed`).
- [x] Monitor load, seek and sync map through exact checked helpers equivalent
      to `source_time`/`offset_of_source` (`preview_clock_at`/
      `preview_timeline_at`), touching f64 only at the mpv boundary; black
      previews keep speed 1.
- [x] A non-binary rational rate guard proves plan origin/rate/length, exact
      forward/inverse mappings (one-ulp-sensitive cases) and mpv load/seek.
- [x] Existing extend/preview/TUI tests updated to exact `Seconds` and pass,
      plus full `scripts/check.sh`; review clean.

## Plan

- Change `ExtendPreviewSpec`/`ExtendState`/`ExtendPreview` origin and speed to
  `Seconds`; add `preview_clock_at`/`preview_timeline_at` using
  `checked_source_time`/`checked_offset_of_source`.
- Refactor clip planning into exact helpers (keeping `plan_for_armed` within
  the complexity ratchet), update load/seek/sync and test literals.
- Add `extend_preview_maps_a_speed_clip_through_its_rate` with a 1/3× clip and
  inverse-rate case; commit, gate, review and close.

## Outcome

Completed on `fix/audit-extend-preview`, commits `52439cd7..73ac742e`:
- `ExtendPreviewSpec`/`ExtendState`/`ExtendPreview` origin and rate are exact
  `Seconds`; clip plan bounds/material/preview and black origin use exact
  rational timeline↔source arithmetic, with `preview_clock_at`/
  `preview_timeline_at` crossing via checked model helpers only to f64 at the
  mpv boundary; load, seek, sync and frame-step (`step_mode` via
  `seek_to_mode`) all use the exact mapping; `ExtendPreview` overview corrected;
- guards: `extend_preview_maps_a_speed_clip_through_its_rate` (1/3× clip
  origin/load/forward/inverse/seek) and `extend_frame_step_seeks_the_preview_clock`
  (negative 1/3× head step); existing preview/TUI tests migrated to `Seconds`.

Full gate at `73ac742e`: 4565 passed (3651 default + 914 headless), 0 failed /
0 ignored; complexity budget, rustdoc, docs budget, standards and release demo
passed; local `shellcheck` unavailable. Review clean first pass after
F01.1.1 frame-step and F01.2.1 doc fixes.

Deferred: none (Ack: S06 F02.1 + S01 F04.1 both resolved).
