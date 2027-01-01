kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-speaker-motion
parent:
blocked-by:

# Prefer lower-face motion over noisy mouth-aspect when mapping speakers

## Context

On the Star Magnolia review, `experts/clip/speakers.json` inverted the two
speakers: it mapped `speaker_3 -> right` and `speaker_4 -> left`, while the
left host is `speaker_3` and the right host is `speaker_4`.  The face camera
then cropped the listener's seat (`#22`, `#38`, `#42`).  The 5->68 landmark
mouth-aspect ratio produces false spikes on the glasses-wearing speaker, so
mean normalized MAR over sampled turns points at the wrong side.  Pixel
motion in each face's lower-face ROI around the mouth/jaw is direct evidence
of who is talking and is robust to landmark noise.

## Acceptance

- [x] `python3 -m unittest discover -s python/ml -p 'test_*.py'` covers the
  lower-face ROI motion helper on synthetic aligned mouth changes.
- [x] `cargo test -p clip-expert speakers` proves rows carrying `mouth_motion`
  choose the moving-mouth side even when MAR is inverted, while legacy rows
  still use MAR.

## Plan

1. In `visual_cv.py`, track previous frame grayscale rows and face boxes per
   camera group; add `mouth_motion` to each face by sampling the lower-face
   ROI in both frames aligned to their face boxes.  Keep pure helper for tests.
2. Extend `frames::Face` with optional `mouth_motion`; in
   `speaker_side_map`, use it when any row carries it, falling back to `mar`.
3. Update clip docs and a speakers integration fixture check; run full gate.

## Outcome

`feat/clip-speaker-motion` (two commits: code/tests/docs, ticket close)

- `python/ml/visual_cv.py`: `lower_face_motion` samples the aligned lower-face
  mouth/jaw ROI against the previous sampled frame and records
  `mouth_motion` on each detected face; frame loop tracks previous faces per
  camera group and matches by x/size. Pure helper tests cover static,
  moving and box-shifted faces.
- `frames::Face` carries `mouth_motion`; `speaker_side_map` prefers finite
  mouth motion across the whole frames file and falls back to `mar` for old
  rows. Unit and CLI integration tests prove an inverted MAR row with correct
  mouth motion maps left/right correctly.
- Docs updated (`docs/experts/clip.md`).

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,932 passed, 0 failed**
(3,155 default / 777 headless); Python sidecar 17 tests OK; clippy, rustdoc,
line/complexity budgets, docs paths, version and ticket gates green.
Residual: existing Star Magnolia CV files predate `mouth_motion`; their
`speakers.json` should be regenerated with `--speaker-pin speaker_3=left
--speaker-pin speaker_4=right` (or a fresh `clipgen cv` run) before re-planning.
