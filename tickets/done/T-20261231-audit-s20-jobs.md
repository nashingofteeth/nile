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
      complexity/doc/standards/tickets and diff checks pass; quick gate rerun
      pending primary after review fixes.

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
  pass.
- Quick gate (`scripts/check.sh --quick`): 5,136 passed, 0 failed, 0 ignored.
  failed, 0 ignored; not rerun after the review fixes (primary reruns).
- Review fixes (commit `a98c884f`, plus this ticket note):
  - F01: removed the stale `graph/normalize.rs` spawn budget and made
    `scripts/standards-boundaries.sh` check exact spawn-allowlist equality for
    ffmpeg/ffprobe and mpv (stale, over-budget and unlisted budgets fail);
    self-test mutations and
    `test_expected_spawn_allowlist_matches_actual_spawn_counts` pin it.
  - F02: stderr capture now reads raw bytes line-by-line and decodes each line
    lossily (`read_until` + `from_utf8_lossy`), so non-UTF-8 metadata before
    loudnorm JSON cannot truncate the measurement; guard
    `a_measurement_with_non_utf8_metadata_still_parses_gain`.
  - F03: measurement and encode progress map onto one monotonic output-seconds
    timeline (measurement fills the first 10%, encode the rest), with a
    job-layer non-decreasing frame guard; guard
    `normalize_measurement_progress_does_not_regress_job_progress`.
  - F04: `docs/pitfalls/mpv-ffmpeg.md` and `PITFALLS.mpv-ffmpeg.045` now scope
    measurement progress/cancel to callback-aware deliverable/job callers and
    state plain export/export_quiet stays blocking; guard
    `test_mpv_ffmpeg_doc_scopes_measurement_progress_to_callback_callers`.
  - Review-fix verification observed: `nle-ffmpeg` 161 passed (including the
    two new guards); `nle-core` 1,143; `nle-store` jobs 24; `nile` jobs::tests
    36, serve::tests 41, headless startup 5; integration jobs 13;
    `behaviour_export` normalize 2, `cmd::export` 3, `cmd::schedule` 19;
    default and headless clippy, rustdoc, fmt, line/complexity/doc budgets,
    standards (434 rules), boundaries self-test and check, docs-paths,
    tickets check, python `scripts/tests` 95 tests and `git diff --check`
    pass. Quick gate not run per instruction.
