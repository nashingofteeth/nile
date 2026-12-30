# Render reports

Read before touching `nle-core/src/report.rs`, `crates/nle-store/src/report.rs` (sidecar I/O), `nile report`, or export. Registry: `PITFALLS.render-report.*`.

A report belongs to the output file (`out.mp4` → `out.mp4.report.json`), is read without a project, and carries its own schema version. The frame map is piecewise over the union of cuts on unmuted video tracks (topmost material wins; all-gaps is black; blends report both sides), not one row per frame; it runs to `timeline.end()` across every track so a trailing audio bed or muted longer track is padded with black. Frame boundaries use exporter rounding `round(timeline × fps)`; zero-frame spans are skipped and `frame_count` is probed from the finished file.

The report records `fit` and `canvas`; CV checks read them from the report (work-in-frame uses canvas for `contain`/`cover`; a report without canvas makes those unverifiable rather than guessing). Chunked exports write the same sidecar with `windows`; the frame map is still the whole output. A report is consumed by `nile annotation check`/`annotation.check`; a write failure keeps the video: synchronous export logs `report <path> not written: <error>` and returns the note `· report failed`, while a background job logs `job #N report not written: <error>`. Product checks go output → source → sample grid (never sample the composite or index products by output frame). Guards: `crates/nle-core/src/report.rs` tests, `crates/nle-cli/src/cmd/export.rs` report tests, `annotation_check_crop_stable_reads_the_authored_plan`.

## CPU residuals (settled)

Split agents follow the machine-relative worktree policy (`usable = nproc/2`, at most `usable/4` agents, cap 4, `CARGO_BUILD_JOBS=usable/agents`; `docs/worktrees.md`). Do not pin x264 `-threads`: the opt-in `--parallel` scheduler is the throughput path, and auto stays single-worker (`docs/history.md`). Cache completeness is a `<key>.complete` marker or content hash, not a manifest; the 500 ms jobs poll (`tui/jobs.rs::poll_jobs`) is a UI throttle, not a lock.
