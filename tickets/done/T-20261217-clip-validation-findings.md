kind: ticket
status: done
area: crop-keyframes
branch: fix/clip-validation-findings
parent:
blocked-by:

# Fix two crop/angle defects found by Star Magnolia validation

## Context

A read-only re-plan of Star Magnolia with the refreshed CV rows exposed two
general planner defects:

1. `pale` ROI priority over hand material chased static pale piles/background
   (white petals/paper) instead of the action and regressed work-camera crops.
2. The angle `speaker_activity` post-pass preferred noisy `mouth_motion` for
   absolute silence detection, so silent face shots (`clip_05` opening/tail)
   were never re-angled.  With `--turns`, diarized speech intervals are the
   right speech clock; when absent, legacy MAR is safer than pixel ROI motion.

## Acceptance

- [x] `cargo test -p clip-expert plan::crop_plan` proves pale remains a fallback
  when no hand material is detected and does not override hand material.
- [x] `cargo test -p clip-expert judge::backstops` proves speech intervals keep a
  speaking face span, silence re-angles a no-turn face span to visible work,
  and legacy MAR/motion fallbacks still work.
- [x] Re-running the Star Magnolia validation plans shows the silent clip 5
  opening/tail re-angled and reduced crop regression on work shots.

## Plan

1. Demote `pale` below material/vivid in work-camera target selection; update
   tests/docs and the crop ticket outcome if needed.
2. Thread diarized speech intervals from `--turns` into the angle backstops
   (`plan_judged_angles_full`/`apply_backstops`), using turn overlap for
   `speaker_activity`; fall back to MAR first then motion when no turns.
3. Add regression tests; regenerate/compare validation plans; full gate.

## Outcome

`2eeb43f3` `fix(clip): refine validation crop and angle backstops`

Validation setup: read-only `clipgen plan` on a copied project (`active=2`) with
the refreshed Star Magnolia CV rows (`pale` + `mouth_motion`), corrected
`speakers.json`/`subjects.json`, the diarized turns, old judge angle fixtures,
and `--crop-motion --angles`; composite clips were replayed per moment with
temporary single-span selections because the CLI angle fixture is single-span.
Old plans came from `experts/clip/plans/star-clip_*-propose.log`; human targets
were sequences `#3/#5/#7/#9/#11`.

Fixes from that pass:
- `pale` is now a fallback behind hand material/vivid (static pale piles and
  background were causing wrong-side crops on clip_03 and clip_02).
- `speaker_activity` uses diarized speech turns when provided (meaningful
  overlap = at least 0.25 s and 25% of the span); without turns it prefers
  landmark MAR over pixel mouth motion.
- Backstop camera mapping uses the full camera-asset map instead of only
  single parts covering the whole candidate, and gaze avoidance requires all
  visible faces off-camera so a listener's gaze does not move the speaker shot.
- Regression tests cover pale fallback/priority, speech vs silence spans,
  legacy MAR fallback, and listener gaze.

Validation results (old -> new, human crop MAE in source-width points):
- clip_01: 8.48 -> 11.11 (composite moments; structural trim/tail edits differ)
- clip_02: 12.75 -> 7.32; CAM1 opening crop 54.5 -> 18.75 vs human 19.18
- clip_03: 12.91 -> 12.05 (19/78 human samples on structurally removed shots)
- clip_04: 9.46 -> 10.97 (composite moments; head trim and CAM3 removal manual)
- clip_05: 10.14 -> 10.19; opening/tail silent CAM1 shots now re-angle to work
- Across all clips crop keys 92 -> 76 and direction reversals 10 -> 5; the
  safe-zone/reversal optimizer reduced key churn without guaranteeing lower
  MAE where the human manually retimed cuts or reframed work cameras.

Timestamp packet check: `nile sheet --timestamps --columns 3` on the clip_05
opening produced `0.0s / 0.5s / 1.0s` cell labels, matching the prompt formula
`duration * c / columns`.

Project state: combined `experts/clip/cv/star-clip_*.json` files updated from
the refreshed per-camera rows, `speakers.json` regenerated automatically
(`speaker_3 -> left`, `speaker_4 -> right`, `confidence 1.0`); `nile.json`
untouched.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,993 passed, 0 failed**
(3,206 default / 787 headless); clippy, rustdoc, budgets, docs/version/ticket
gates green.
Residual: automatic planning still does not reproduce manual structural edits
(head trims, moving a speaker cut earlier for the final word, removing a
specific angle shot, extending tails) and work-camera crop MAE remains ~7-12
points versus hand-reframed targets.
