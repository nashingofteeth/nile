# Render reports

Read before touching `nle-core/src/report.rs`, `nile report`, or the export
path.

- **A report belongs to the output file, not the project.** It is written
  beside the video (`out.mp4` → `out.mp4.report.json`) and read without a
  project. Moving or renaming the video leaves the sidecar behind; the map is
  not project state and carries its own schema version.
- **The frame map is piecewise, not per frame.** Spans come from the union of
  cuts on unmuted video tracks; the topmost track with material wins and only
  all-gaps is black. A blend reports both source sides. Do not expand this to
  one row per frame.
- **v2 records the fit and canvas.** `fit` and `canvas` say how the render
  mapped each layer onto the output; the CV checks read the fit from the
  report (`work-in-frame` also reads the canvas for `contain`/`cover` geometry,
  static or keyed), so a hand-edited `nile.json` cannot skew a verdict at the
  same revision. A report without a canvas makes a `contain` or `cover`
  `work-in-frame` check unverifiable ("re-export") rather than guessing the
  pad/centre crop, and a zero canvas is refused on load.
  (`subject-in-frame` needs no canvas and stays unverifiable on cover.)
- **Frame boundaries use the exporter's rounding**, `round(timeline × fps)`.
  Zero-frame spans are skipped, so a sub-frame sliver cannot create a bogus
  mapping. `frame_count` is probed from the finished file; the map ends at the
  planned frame grid.
- **The map runs to `timeline.end()`, across every track.** A trailing audio
  bed or a longer muted video track is padded with picture black; seed the
  final cut or the map stops at the last visible picture and those frames
  resolve to `None`.
- **Chunked exports write the same sidecar.** `windows` lists the scheduler's
  half-open frame ranges; the frame map is still the whole output.
- **A report is read, not just printed.** `nile annotation check` (and the
  protocol's `annotation.check`) consumes it to evaluate a sequence's
  expectations over the frame map.
- **Product checks go output → source → sample grid.** A `subject-in-frame`
  check calls `locate(frame)` for `(clip, asset, source)`, then
  `SampleGrid::index_at(source)` on the `a1-…` product, resolves the clip's
  effect stack at `timeline_offset_of(source)` (`Effect::resolved_stack` /
  `Effect::at`), and projects the box through the resolved geometry. Never
  sample the composited render and never index the product by output frame:
  the detector sampled the source asset on its own clock.
- **A report write failure must not lose the video.** Log it and keep the
  export; the summary says `report failed`.

## CPU residuals (settled)

- **Split agents stay at 2–3.** Each worktree has its own `target/`, and
  `CARGO_BUILD_JOBS=4` already saturates a loaded box; more agents add memory
  and fixture-cache contention without a measured gain (`docs/worktrees.md`).
- **Do not pin x264 `-threads`.** libx264 is already multithreaded; the opt-in
  `--parallel` scheduler is the throughput path, while auto stays single-worker
  because local x264/VAAPI short exports showed no gain (`docs/history.md`).
  Pinning two threads would slow each chunk and add a second control.
- **Cache completeness is the marker, not a manifest.** Fixture media publishes
  a complete directory as `<key>.complete`; proxy/analysis caches use content
  hashes plus their completeness checks. A manifest would be a second source
  of truth no reader needs.
- **The 500 ms jobs poll is not a lock.** It is the jobs-panel throttle
  (`tui/jobs.rs::poll_jobs`); 500 ms keeps `job.list` off the protocol hot path
  while a progress row stays current. Do not shorten it without a profiled
  reason.
