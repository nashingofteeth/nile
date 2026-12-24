kind: ticket
status: active
area: intents
branch: feat/verifiable-flagship-certification
parent: T-20261217-verifiable-edit-loop
blocked-by:

# Verifiable edit loop Stage 3: flagship expert and certification

## Context

Stages 0–2 gave proposals evidence previews, a TUI review queue and bounded
perception/expectation checks. The clip expert is the furthest along, but its
`run` path applies without recording the preview evidence it reviewed, and
there is no fixture acceptance harness that proves an expert run end to end
without putting expert lifecycle code in nile. This stage adds a kit-owned
certification report/harness and polishes the clip expert's inspect -> propose
with expectations -> review evidence -> apply -> record loop.

## Acceptance

- [ ] `nle-expert-kit` defines a versioned certification report schema
      (`nile.expert-certification/1`) with expert provenance, prompt,
      base/final revisions, ordered stage steps (`inspect`, `propose`,
      `review`, `apply`, `record`), evidence bundles, run record reference,
      explicit failure step/reason, validation and atomic workspace persistence
      under `certifications/<run id>.json`; unit tests reject malformed reports.
- [ ] Expert runs review intent evidence before proposing-only/apply and record
      it in the run ledger; a missing preview evidence bundle fails cleanly.
- [ ] `clipgen inspect` prints a read-only project/transcript/selection summary
      and `clipgen certify` drives inspect -> plan/propose with expectations ->
      preview evidence (read-only revision check, non-empty diff/refs, all
      expectation verdicts pass) -> apply -> persisted run and certification
      records; failures persist a failed run and explained certification
      report naming the failed step/reason.
- [ ] Fixture acceptance tests reproduce a passing certified clip run on the
      checked-in 2-cam show + transcript with evidence, outputs, sequences and
      workspace-only artifacts; a failure fixture (no transcript) produces an
      explained failed certification; no render/job calls.
- [ ] Docs (`docs/experts.md`, `docs/experts/clip.md`, skill, pitfalls),
      `PLAN.md` and expert manifest requirements stay current; full gate,
      review and close.

## Plan

- Add `nle-expert-kit::certification` (pure report types + recorder/validation
  + atomic save/load through `ArtifactStore`) and `RunEvidence` on the run
  record; test validation, round-trip and atomic writes.
- Extend the clip expert with `inspect` (read-only project/media/transcript/
  selection summary), shared propose+review flow, evidence capture in runs,
  and `certify` with step-by-step failure capture. Keep certification and
  restart logic out of `nile`; the expert never renders or spawns ffmpeg.
- Add fixture tests under `experts/clip/tests/` covering `inspect`, `certify`
  success (evidence, run/cert workspaces, sequences, no jobs), and explained
  failure; update CLI help/manifest requirements and docs within ceilings.
- Run focused tests, branch gate, `nile-review`, fix findings, close ticket,
  merge `--no-ff`, verify `main`, push and track CI.
