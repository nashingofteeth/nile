kind: ticket
status: active
area: tooling
branch: fix/audit-s10-monitor
parent:
blocked-by:

# Fix S10 monitor, composite and proxy-window audit findings

## Context
The S10 audit of the monitor/composite/proxy-window path found five gaps:
F1.1 long proxy-required Text (and Adjustment) segments were treated atomically
by the window planner guard `!matches!(seg, Clip(_))`, so a 20 s title became
one unbounded proxy render even though `trim_segment` slices both; F1.2 `run`
only announced Ready for focus raw/gap or rendered proxy units, leaving raw/gap
units away from focus out of `preview_ready` after Done so `still_target` /
`needs_stream` treated paused raw playback as uncovered; F1.3 the mpv IPC
reader kept stale `time_pos`/`duration`/`eof` across `end-file` and loads, so a
failed load after EOF left `app.eof` stale; F1.4 one unkeyed pending-audio slot
was overwritten by overlapping `load_with_audio` calls, giving the first file
the second master and the second no `audio-add`; and F1.5
`docs/pitfalls/mpv-ffmpeg.md` claimed stdio was captured although the spawn
relies on `--no-terminal` instead.

## Acceptance
- [ ] F1.1: long proxy-required Text/Adjustment segments split into bounded
      windows through `split_for`/`trim_segment`; guard
      `a_long_text_and_adjustment_proxies_are_windowed` in
      `crates/nle-cli/src/preview/tests/windows.rs` shows 20 s text becomes
      multiple <=6 s windows.
- [ ] F1.2: every raw/gap unit is announced ready alongside rendered ranges
      and `preview_ready` covers raw windows after Done; guard
      `a_finished_proxy_build_leaves_raw_windows_ready` in
      `crates/nle-cli/src/tui/tests/preview.rs`.
- [ ] F1.3: `end-file` and load requests clear stale position/duration/eof
      state; guard `end_file_clears_stale_position_and_eof` in
      `crates/nle-cli/src/mpv.rs`.
- [ ] F1.4: pending audio masters correlate FIFO to load requests and own
      `file-loaded` order; guard `a_second_load_before_file_loaded_keeps_its_audio`
      in `crates/nle-cli/src/mpv.rs`.
- [ ] F1.5: `docs/pitfalls/mpv-ffmpeg.md` accurately names `--no-terminal`
      and the inherited stdio; `spawn_args_ignore_user_config` pins it.
- [ ] Focused and preview/mpv/tui suites, clippy/fmt/line/complexity/doc/
      standards/tickets/diff checks pass; quick gate is left for the primary
      session.

## Plan
- Only transitions stay atomic in `plan_focus`; split Text and Adjustment
  through `split_for` and build their window segments with `trim_segment` like
  clips. Rust concept: replace a negative `!matches!(Clip)` guard with an
  explicit `Transition` arm so new segment variants default to the sliced
  path rather than silently becoming unbounded renders.
- In `windows::run`, assemble the placeholder EDL once and emit Ready for
  every render-free raw/gap unit range before the render loop, then emit
  rendered ranges as each window finishes. Keep focus raw early handover and
  let the TUI's ready-range union cover raw windows after Done. Rust concept:
  make the ready contract total over the plan's units instead of special-casing
  focus.
- Reset `PlaybackState` load fields on `load_audio` and `end-file`, and gate
  TUI `eof` on `file_loaded`. Rust concept: a single state type with an
  explicit transition reset instead of relying on every mpv property to arrive
  again.
- Replace the single `pending_audio` slot with a `VecDeque<Option<PathBuf>>`,
  pushing one entry per load command (including `None`) and popping one per
  `file-loaded`; document mpv's loadfile/`file-loaded` ordering near the queue
  and in the pitfall note. Rust concept: a FIFO queue keeps request/event
  pairing aligned when async responses overlap.
- Rewrite the mpv isolation/state prose in place within the doc budget and pin
  `--no-terminal` with an explanatory assertion in the spawn-args test.

## Outcome
Pending.
