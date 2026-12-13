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
- [ ] Fixture rows exist for `luma3`, `vivid` and `subject`.
- [ ] `--crop-analysis` produces the rows from the report grid and the clip's
  visible window.
- [ ] `scripts/clip-parity.py` covers the new rows.
