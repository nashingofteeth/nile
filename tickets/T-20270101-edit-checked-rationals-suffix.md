kind: ticket
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Replace remaining unchecked rationals in edit/ and fix SyncPlan suffix_len for Text/Adjustment

## Context
Hostile-rational hardening (`T-20261230-audit-keyed-rationals` and earlier) moved
most timeline arithmetic to `checked_add`/`checked_sub`, but several hot paths in
`crates/nle-core/src/edit/` still use raw `Rational64` (`+`, `-`, `+=`) or
unchecked `Track::start_of`/`Track::end` (which panic in debug and wrap in
release on coprime denominators):
- `crates/nle-core/src/edit/transitions.rs:674` (`acc += s.duration();` in `blend_ends_at`)
- `crates/nle-core/src/edit/trim/blend.rs:452` (`t - seg_start`)
- `crates/nle-core/src/edit/clip/delete.rs:59, 67, 81, 87, 93, 95, 102, 133, 153, 168, 333, 362, 380`
- `crates/nle-core/src/edit/clip/insert.rs:202, 210` (`start - si_start`, `end - tr.start_of(ei)`)
- `crates/nle-core/src/edit/clamp.rs:140` (`prev.duration += gap.duration;`)
- `crates/nle-core/src/edit/mod.rs:711` (`*cap - matched` in `suffix_len`)

In addition, `SyncPlan::between` (`crates/nle-core/src/edit/mod.rs:622-640, 693-725`)
delegates `backward_compatible` directly to `forward_compatible`, which compares
`old_off == new_off` for `Segment::Text` and `Segment::Adjustment`. When a text
or adjustment segment's head is trimmed (`od != nd`), `ooff != noff`, so
`suffix_len` fails to match the unchanged tail (unlike `Segment::Clip`). Lines
`704-707` also compute `orem`/`ooff` and `nrem`/`noff` twice identically.

## Acceptance
- [ ] All raw `+`/`-`/`+=` operations on `Seconds` in `edit/transitions.rs`,
      `edit/trim/blend.rs`, `edit/clip/delete.rs`, `edit/clip/insert.rs`,
      `edit/clamp.rs`, and `edit/mod.rs` (`suffix_len`) use checked arithmetic
      (`checked_add`/`checked_sub`), returning `EditError::TooLong` (or safe
      saturation/skip in `clamp`) instead of panicking on overflow.
- [ ] `blend_ends_at` and edit planners use `Track::checked_start_of` /
      `Track::checked_end` where untrusted/intermediate durations can appear.
- [ ] `SyncPlan::between`'s `backward_compatible` matches unchanged tails for
      head-trimmed `Segment::Text` and `Segment::Adjustment` (comparing distance
      from segment end rather than distance from start), and removes the
      duplicate `orem`/`ooff` and `nrem`/`noff` subtractions.
- [ ] Unit tests in `crates/nle-core/src/edit/tests/rational.rs` and
      `edit/tests/adjustment.rs` (or `tracks.rs`) cover the hostile-rational
      paths and head-trimmed text/adjustment `SyncPlan::between` behavior.
- [ ] `scripts/check.sh --quick` passes.

## Plan
- Sweep the listed files in `crates/nle-core/src/edit/` for unchecked `Seconds`
  arithmetic and replace with `checked_add`/`checked_sub` and
  `checked_start_of`/`checked_end`.
- Update `backward_compatible` in `crates/nle-core/src/edit/mod.rs` to receive
  tail offsets (`ot`, `nt`) or compare tail alignment cleanly for `Text` and
  `Adjustment` (while keeping `Clip` source-at-tail matching), and clean up
  `orem`/`nrem` reuse in `suffix_len`.
- Add focused tests proving coprime-denominator refusal (no panic) and symmetric
  `SyncPlan::between` start/delta on head-trimmed `Text` and `Adjustment`.

## Outcome
