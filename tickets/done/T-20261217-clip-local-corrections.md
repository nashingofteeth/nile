kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-local-corrections
parent:
blocked-by:

# Localize crop feedback corrections to the note's shot

## Context

`clipgen corrections` accumulates every crop note on a sequence into one
`CropAdjust` with a summed shift and scale, so a note on one shot changes the
whole clip.  On the Star Magnolia review, notes on different shots of clip 01
(or opposing notes on one shot) collapsed or cancelled, and phrases such as
"move to the left, not to the right" or "overcorrected too far to the right"
were rejected or read in the wrong direction.  The correction document must
keep the containing shot's source range and the note's own direction so a
re-plan applies the nudge only where the human left it.

## Acceptance

- [x] `cargo test -p clip-expert plan::pins` and
  `cargo test -p clip-expert plan::crop_plan` prove per-shot notes become
  separate adjustments, opposite directions are read correctly, and keyed
  crops change only inside the corrected source range.
- [x] `clipgen corrections` output on a two-shot fixture retains each shot's
  `asset`/`start`/`end`; re-planning with `--corrections` leaves keys outside
  the range untouched.

## Plan

1. Extend `CropAdjust` with optional `asset`, source `start`/`end` and
   document defaults for older hand-written files.  Coalesce only entries on
   the same shot; keep separate shots independent.
2. Make the note parser direction-aware: honour a leading prohibition, skip a
   negated trailing side ("not to the right"), invert "overcorrected too far
   right/left", and parse milder/further strengths without guessing ambiguous
   notes.
3. Apply windowed adjustments to crop keys in `crop_plan` (one-frame hold at
   an interior boundary), leaving the legacy whole-candidate scale/shift path
   for windowless entries.
4. Update `docs/experts/clip.md` and re-export the new accessor; run focused
   tests then `CHECK_SKIP_INSTALL=1 scripts/check.sh` (or `--quick`).

## Outcome

`fb090334` `feat(clip): localize crop feedback corrections to the note's shot`

- `CropAdjust` carries `asset`/`start`/`end` (the containing shot's source
  span); entries on one shot coalesce and separate shots stay separate.
  Windowless entries remain the legacy whole-candidate nudge.
- New `plan::crop_notes` parses clauses independently: contrast sides after a
  comma ("not to the right") are ignored, overcorrections invert the named
  direction, and milder/further strengths scale the nudge.
- New `plan::crop_adjust` overlays source-windowed nudges on crop keys (seeding
  a static window when no plan exists) with a one-frame boundary hold; the
  planner passes all sequence adjustments through and filters per asset/span.
- Tests: two-shot separation, direction/overcorrection parsing, keyed overlay
  boundaries, wrong-asset/out-of-range no-ops, static seeding and CLI
  `corrections.json` source windows.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh` (full) and `--quick`:
**3,936 passed, 0 failed** (3,159 default / 777 headless); clippy, rustdoc,
line/complexity budgets, docs paths, version and ticket gates green.
Residual: crop notes that only ask to move a keyframe sooner or copy the
previous shot's crop still resolve as `unresolved` rather than guessing.
