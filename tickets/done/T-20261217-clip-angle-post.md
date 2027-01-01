kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-angle-post
parent:
blocked-by:

# Angle post-pass: leave a silent face-camera hold for visible work

## Context

Reviewer notes on Star Magnolia called out cuts to a speaker who was not
speaking or doing anything (`#37`, `#38`, `#42`).  The judge/backstops can
re-angle an unusable work span, an off-camera gaze or an empty cutaway, but a
face-camera span with no mouth activity was left alone.  Add an angle
post-pass over per-frame face activity that moves a silent face span to a
work camera only when that camera actually shows visible work.

## Acceptance

- [x] `cargo test -p clip-expert judge::backstops` covers silent-face re-angle to
  visible work, active-face hold, absence of activity data (leave alone), and
  no-visible-work fallback (never cut to an empty work shot).

## Plan

1. Add `speaker_activity` to `judge::backstops`: read per-frame
   `mouth_motion` when present, fall back to `mar`; require >=3 samples and a
   median above the speech floor.
2. Re-angle only face-camera spans whose median activity is silent, choosing
   the work camera with the strongest usable work coverage; keep precedence
   gaze > activity > work > brightness.
3. Document the pass and run the focused tests, then the full gate.

## Outcome

`2b887ba8` `feat(clip): re-angle silent face holds to visible work`

- `judge::backstops::speaker_activity` reads max per-row `mouth_motion`
  (falling back to legacy `mar`), requires >=3 samples, treats a median below
  1.0 motion / 0.05 MAR as silent, and re-angles the face-camera span to the
  work camera with the strongest usable work coverage.  Missing activity
  data and empty work frames keep the face span.
- Layering is gaze > activity > work > brightness > judge; the new pass is
  tested directly with silent, active, missing-data, empty-work and
  legacy-MAR fixtures.
- Docs describe the speech-activity pass.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,970 passed, 0 failed**
(3,186 default / 784 headless); clippy, rustdoc, line/complexity budgets,
docs paths, version and ticket gates green.
Residual: speech activity is inferred from sampled CV rows, not diarization
turns; rows without `mouth_motion`/`mar` are left untouched as missing data.
