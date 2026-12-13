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
- [x] `--crop-analysis` produces the rows from the report grid and the clip's
  visible window.
- [x] `scripts/clip-parity.py` covers the new rows.

## Outcome

One commit over `66e34505` (`056453ec`):

- `visual_cv.py` emits `luma3` (left/centre/right mean luma) on every row,
  next to the existing `vivid`/`material`/`motion` regions; Python tests cover
  the thirds split and a short raster.
- `clipgen cv --crop-analysis HASH` validates the fresh `subject_boxes`
  product (kind, asset, sampler version, size/mtime) before sampling, then
  merges its face boxes into `subject` rows at the sampled source times
  (nearest covering sample, largest face, normalized centre/area). This is the
  product sampler's grid and the clip's sampled window; `cv` samples the
  source asset, so no render-report output grid is involved. The ticket's
  "report grid" is recorded as the sample grid.
- `experts/clip/fixtures/cv-rows.json` carries `luma3`/`vivid`/`subject` rows,
  with a Rust reader test; `scripts/clip-parity.py --frames` now refuses rows
  without `luma3` and reports which richer keys are present.
- Docs (`experts/clip.md`, `SKILL.md`, `clipgen-port.md`) drop the "sidecar
  cannot emit these rows" and "cv still needs" notes.

Not done: `sharp` stays external, and sampling a rendered clip for
`verify`/`audit` remains outside `cv`.

Verified: 364 `clip-expert` unit tests, 14 Python sidecar tests, both clippy
gates and the quick gate (**3,460 passed**, 2,808 default / 652 headless).
