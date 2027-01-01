kind: ticket
status: done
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
- Branch `fix/audit-s20-jobs`, base `7102f885`; commits `e39d95be` (docs and
  maintenance contract tests), `ae5ca68f` (normalize cancel/progress and
  unwind-safe temp cleanup with guards, standards and boundary script), plus
  this ticket close.
- F20.1: `docs/pitfalls/protocol.md` restores the hard-link/staged-copy publish
  contract and the accepted check→rename and cancel-at-commit residuals, and
  notes panic cleanup and measurement progress/cancel; maintenance contract
  test `test_protocol_jobs_docs_publish_and_cancel_race_residuals` pins the
  residuals and the `docs/cli.md` pointer.
- F20.2: `nle-core::jobs` module doc now states pure data/model with durable
  I/O in `nle_store::jobs`; `test_core_jobs_module_doc_claims_no_io` pins it.
- F20.3: `measure_normalize_gain_with` and the shared stderr-capturing ffmpeg
  runner support progress and cancel; `export_quiet_progress_cancel` jobs
  kill a blocked measurement promptly and emit progress, while plain exports
  keep their normalize path. Guards:
  `a_cancelled_normalize_job_does_not_wait_for_measurement`,
  `a_deliverable_measurement_reports_progress`; docs/standards updated
  (`PITFALLS.mpv-ffmpeg.045`, `AGENTS.30`).
- F20.4: `RenderTempGuard` RAII Drop removes hidden temp and staging paths on
  renderer and dispatch exits, including panic unwind; guard
  `a_panicking_renderer_leaves_no_render_temp`.
- Verification observed: `nle-core` 1,143 passed, 0 failed, 0 ignored;
  `nle-store` jobs 24 passed; `nle-ffmpeg` 159 passed; `nile` jobs::tests 36
  passed, serve::tests 41 passed, startup headless 5 passed; integration
  `serve_jobs`/`job_batch_cli`/`serve_job_events`/`serve_job_presets` 13
  passed; `behaviour_export` normalize 2, `cmd::export` 3, `cmd::schedule` 19
  passed. Default and headless clippy, rustdoc, `cargo fmt --check`,
  `line-budget`, `complexity-budget`, `doc-budget` (31 docs, 4,682 lines),
  `standards` (434 rules: 408 enforced, 0 enforceable, 0 code-shape, 26
  rationale), `standards-boundaries` self-test and check, `docs-paths`,
  `tickets.sh check`, python `scripts/tests` 93 tests and `git diff --check`
  pass. Quick gate (`scripts/check.sh --quick`) not run per instruction;
  pending primary.
