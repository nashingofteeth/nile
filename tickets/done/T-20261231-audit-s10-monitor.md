kind: ticket
status: done
area: tooling
branch: fix/audit-s10-monitor
parent:
blocked-by:

# Fix S10 monitor, composite and proxy-window audit findings

## Context
The S10 audit of the monitor/composite/proxy-window path found five gaps:
F1.1 long proxy-required Text segments were treated atomically by the window
planner guard `!matches!(seg, Clip(_))`, so a 20 s title became one unbounded
proxy render even though `trim_segment` slices text (Adjustment already became
a Mix span and was split as a composite span; the guard now covers both); F1.2 `run`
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
- [x] F1.1: long proxy-required Text segments split into bounded windows
      through `split_for`/`trim_segment` (Adjustment Mix spans were already
      windowed); guard `a_long_text_and_adjustment_proxies_are_windowed` in
      `crates/nle-cli/src/preview/tests/windows.rs` shows 20 s text becomes
      multiple <=6 s windows and confirms the adjustment span too.
- [x] F1.2: every raw/gap unit is announced ready alongside rendered ranges
      and `preview_ready` covers raw windows after Done; guard
      `a_finished_proxy_build_leaves_raw_windows_ready` in
      `crates/nle-cli/src/tui/tests/preview.rs`.
- [x] F1.3: `end-file` and load requests clear stale position/duration/eof
      state; guard `end_file_clears_stale_position_and_eof` in
      `crates/nle-cli/src/mpv.rs`.
- [x] F1.4: pending audio masters correlate FIFO to load requests and own
      `file-loaded` order; guard `a_second_load_before_file_loaded_keeps_its_audio`
      in `crates/nle-cli/src/mpv.rs`.
- [x] F1.5: `docs/pitfalls/mpv-ffmpeg.md` accurately names `--no-terminal`
      and the inherited stdio; `spawn_args_ignore_user_config` pins it.
- [x] Focused and preview/mpv/tui suites, clippy/fmt/line/complexity/doc/
      standards/tickets/diff checks pass; quick gate passes.

## Plan
- Only transitions stay atomic in `plan_focus`; split Text segment windows
  through `split_for`/`trim_segment` like clips (Adjustment already arrives as
  a Mix span and splits through `split_for`). Rust concept: replace a negative
  `!matches!(Clip)` guard with an explicit `Transition` arm so new segment
  variants default to the sliced path rather than silently becoming unbounded
  renders.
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
- Branch `fix/audit-s10-monitor`, commits `b4f0782b..HEAD`: `b4f0782b`
  (claim), `4b548247` (F1.1), `4257474a` (F1.2), `99a74689` (F1.3),
  `b4ee5bcb` (F1.4), `d992295c` (F1.5 docs),
  `d03dec64` (cargo fmt), `bcfef58a` (keep unscoped composite builds off
  the placeholder EDL), plus this ticket-close commit.
- F1.1: `plan_focus` now keeps only `Segment::Transition` atomic; proxy
  Text segment windows are split with `split_for` and sliced with
  `trim_segment` like clips. Adjustment already forced a Mix span and split
  through `split_for` before this change; the guard confirms both still
  produce [0,6),[6,12),[12,18),[18,20). Rust concept: an explicit Transition
  match arm replaces the negative `!matches!(Clip)` guard so new segment
  variants default to bounded windows. Guard:
  `preview/tests/windows.rs::a_long_text_and_adjustment_proxies_are_windowed`.
- F1.2: scoped `windows::run` assembles the placeholder EDL once, merges
  touching render-free units and announces them Ready before rendering,
  then announces each rendered window; after Done `preview_ready` covers
  raw/gap/proxy units. Unscoped builds (nile edl / composite_segments) stay
  off the EDL callback, preserving gap-only projects without canvas size
  (`bcfef58a`). Rust concept: total ready contract over plan units rather
  than focus special-case. Guard:
  `tui/tests/preview.rs::a_finished_proxy_build_leaves_raw_windows_ready`
  (asserts raw and gap playheads are covered and need no still/stream);
  focused windows suite updated for the merged raw+gap range.
- F1.3: `begin_load` clears `time_pos`/`duration`/`eof`/`file_loaded` on
  every `loadfile` and on `end-file`; TUI `sync` also requires
  `file_loaded` for `eof`. Rust concept: one explicit state-transition
  reset instead of relying on every observed property to refresh. Guard:
  `mpv.rs::tests::end_file_clears_stale_position_and_eof`.
- F1.4: one `VecDeque<Option<PathBuf>>` entry per `loadfile` (including
  `None`) is popped per `file-loaded`, with mpv's ordered loadfile /
  file-loaded pairing documented at the queue and in the pitfall note.
  Rust concept: FIFO queue preserves overlapping request/event pairing.
  Guard:
  `mpv.rs::tests::a_second_load_before_file_loaded_keeps_its_audio`
  (first and second loads receive their own `audio-add` selections).
- F1.5: `docs/pitfalls/mpv-ffmpeg.md` now states stdio is inherited and
  `--no-terminal` keeps mpv off the TUI, and documents load/end-file state
  resets and FIFO pending audio; `spawn_args_ignore_user_config` asserts
  `--no-terminal` with that rationale. The doc stays at its 39-line budget
  and the pitfall text is unchanged in count.
- Verification observed on the final tree: `preview::tests` 48 passed,
  `mpv::tests` 10 passed, `tui::tests` 508 passed, `behaviour_preview` 27
  passed; `cargo check -p nile --no-default-features`, `cargo clippy -p
  nile --all-targets -- -D warnings`, `cargo fmt --all -- --check`,
  `RUSTDOCFLAGS="-D warnings" cargo doc -p nile --no-deps`,
  `scripts/line-budget.sh`, `scripts/complexity-budget.sh`,
  `scripts/doc-budget.sh`, `scripts/standards.sh`,
  `scripts/standards-boundaries.sh`, `scripts/tickets.sh check` and
  `git diff --check` all passed.
- Quick gate (`scripts/check.sh --quick`): 5,116 passed, 0 failed, 0 ignored.

### Review follow-ups
- F01.1 (bug): real mpv v0.42 emits no `file-loaded` for a failed load and
  only one `file-loaded` for back-to-back superseded loadfiles, so popping the
  audio FIFO only on `file-loaded` left stale entries for the next successful
  load. `loadfile` now carries a `request_id`; the success response's
  `playlist_entry_id` binds the pending master, `start-file` tracks the
  current entry, `file-loaded` consumes it, and `end-file` drops a failed or
  superseded entry (unattached entries are cleared on `file-loaded`/start).
  Reader/parser/load state moved to `crates/nle-cli/src/mpv/ipc.rs` to keep
  `mpv.rs` under its 800-code-line budget. Updated guard:
  `mpv.rs::tests::a_failed_or_superseded_load_does_not_misalign_the_audio_queue`
  covers failed (no `file-loaded`), plain `None` after a failed load, backing
  up unattached entries, rapid superseded loads, and the next load; existing
  `a_second_load_before_file_loaded_keeps_its_audio` now uses realistic
  response/start/file-loaded events. `docs/pitfalls/mpv-ffmpeg.md` corrects
  the file-loaded premise.
- F02 (drift): `docs/pitfalls/text.md` now says card/base text splits into
  bounded <=6 s proxy windows like clips.
- F03 (drift): `docs/standards.toml` PITFALLS.mpv-ffmpeg.001 names
  `--no-terminal` and cites `spawn_args_ignore_user_config`; .005 statement
  and `enforced_by` cover state reset plus pending-audio guards; .015 and
  PITFALLS.text.007 cite `a_long_text_and_adjustment_proxies_are_windowed`.
- Review verification observed: `mpv::tests` 11 passed, `preview::tests` 48
  passed, `tui::tests` 508 passed; `cargo clippy -p nile --all-targets -- -D
  warnings`, `cargo check --no-default-features`, `RUSTDOCFLAGS="-D warnings"
  cargo doc -p nile --no-deps`, `cargo fmt --all -- --check`,
  `scripts/line-budget.sh` (mpv.rs 799, mpv/ipc.rs 185),
  `scripts/complexity-budget.sh`, `scripts/doc-budget.sh`,
  `scripts/standards.sh`, `scripts/standards-boundaries.sh`,
  `scripts/tickets.sh check`, `git diff --check` and the 41-test standards
  maintenance contract all passed. Quick gate (`scripts/check.sh --quick`)
  was not rerun per follow-up instruction; primary reruns it.
