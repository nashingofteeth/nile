kind: ticket
status: active
area: tooling
branch: fix/audit-s20-jobs
parent:
blocked-by:

# Fix S20 durable jobs audit findings

## Context
The 2026-12-31 S20 audit of durable jobs found four issues:
- F20.1: `docs/cli.md` points publish/CAS/cancel-race edge cases to
  `docs/pitfalls/protocol.md`, but the Jobs paragraph dropped the documented
  residuals (check→rename window, cancel-at-commit may land `done`).
- F20.2: `crates/nle-core/src/jobs/mod.rs` claims "pure data and file I/O",
  contradicting `nle-core` purity; durable I/O lives in `nle-store::jobs`.
- F20.3: job normalize measurement spawned blocking ffmpeg before the
  cancellable export loop, ignoring cancel and emitting no progress.
- F20.4: a renderer panic unwind after hidden-temp creation escaped
  `run_export_job`'s Result-path cleanup and left a stale temp until startup
  sweep.

## Acceptance
- [x] `docs/pitfalls/protocol.md` restores the check→rename and cancel-at-
      commit residuals and `docs/cli.md` pointer remains true; maintenance
      contract test `test_protocol_jobs_docs_publish_and_cancel_race_residuals`
      pins both.
- [x] Core jobs module doc claims pure data/model with I/O in `nle_store::jobs`;
      maintenance contract test `test_core_jobs_module_doc_claims_no_io` pins
      it.
- [x] Deliverable/job normalize measurement supports cancel and progress while
      plain export behavior is preserved; `a_cancelled_normalize_job_does_not_
      wait_for_measurement` proves prompt cancel and normalize progress test
      proves progress emission.
- [x] Hidden temp/stage cleanup runs on panic unwind too;
      `a_panicking_renderer_leaves_no_render_temp` proves no temp survives.
- [x] Focused tests, jobs/serve/render/normalize suites, clippy, fmt, line/
      complexity/doc/standards/tickets and diff checks pass; quick gate left to
      primary.

## Plan
- Restore residual docs and add maintenance contract tests; fix core module
  doc.
- Thread progress/cancel through `measure_normalize_gain_with` and the shared
  ffmpeg capture runner; add RAII temp guard in render and dispatch; add
  focused guards and standards citations.

## Outcome
- Branch `fix/audit-s20-jobs`, base `7102f885`. Implementation fixes F20.1–F20.4
  with maintenance contract tests and job/normalize guards; verification
  totals recorded here after the final focused run. Quick gate pending primary.
