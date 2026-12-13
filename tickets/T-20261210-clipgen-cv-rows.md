kind: ticket
status: active
area: analysis
branch: feat/clipgen-cv-rows
parent:
blocked-by:

# Richer `clipgen cv` rows and `--crop-analysis`

## Context
`clipgen cv` still lacks the richer `luma3`, `vivid` and `subject` rows and the
`--crop-analysis` path. The report format is `docs/pitfalls/render-report.md`;
sampling is `docs/pitfalls/analysis.md`.

## Acceptance
- [x] Fixture rows exist for `luma3`, `vivid` and `subject`.
- [x] `--crop-analysis` produces the rows from the product's sample grid and
  the clip's sampled window.
- [x] `scripts/clip-parity.py` covers the new rows.

## Outcome

Five slice commits over `66e34505` (`056453ec`, `64732f33`, `beb3c37c`,
`4bccc7c4`, `35168431`), then a clean sync with `main` (`40c4e818`):

- `visual_cv.py` emits `luma3` (left/centre/right mean luma) on every row,
  next to the existing `vivid`/`material`/`motion` regions; Python tests cover
  the thirds split and a short raster.
- `clipgen cv --crop-analysis HASH` validates the fresh `subject_boxes`
  product (kind, asset, sampler version, size/mtime) before sampling, then
  merges its face boxes into `subject` rows at the sampled source times
  (nearest covering sample, largest face, normalized centre/area). This is the
  product sampler's grid and the clip's sampled window; `cv` samples the
  source asset, so no render-report output grid is involved. The ticket's
  "report grid" is recorded as the sample grid. A product that covers no
  sampled time, or yields no face box, is a typed refusal rather than a
  silent empty merge; `CvReport.subject_rows` reports the count.
- `experts/clip/fixtures/cv-rows.json` carries `luma3`/`vivid`/`subject` rows,
  with a Rust reader test; `scripts/clip-parity.py --frames` now refuses rows
  without `luma3` and reports which richer keys are present.
- Docs (`experts/clip.md`, `SKILL.md`, `clipgen-port.md`) drop the "sidecar
  cannot emit these rows" and "cv still needs" notes.

Review follow-ups (all fixed): `luma3` uses column-centre thirds (width <3
repeats its mean); the merge accepts a bare row array and reports/refuses an
empty subject set; the real-sidecar test pins `luma3`/`vivid` on every row; an
integration test imports a real `subject_boxes` product and refuses a
transcript hash; the parity check moved into `parity.clip_common`, validates a
finite three-number `luma3` on every row and has its own unit test.

Not done: `sharp` stays external, and sampling a rendered clip for
`verify`/`audit` remains outside `cv`.

Verified: 364 `clip-expert` unit tests, 9 `cv` integration tests, 14 Python
sidecar tests, the parity-helper test and both clippy gates. After merging the
46-commit `main` advance, the full gate reports **3,556 passed** (2,892
default / 664 headless).
