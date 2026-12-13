kind: ticket
status: active
area: tooling
branch: refactor/api-surface
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness

# Retire test-only production surface and shrink the public API

## Context

The tree carries 40 `#[allow(dead_code)]`. Six of them are production
`Session` methods (`apply`, `undo`, `redo`, `can_undo`, `can_redo`,
`edit_tracks` in `crates/nle-cli/src/session/edit.rs`) whose comment says
"test fixtures and direct-only paths": they exist so unit tests can drive the
direct backend, but they widen the real session API and hide the fact that
the remote backend refuses them.

Eight more are `#[cfg_attr(not(feature = "tui"), allow(dead_code))]` on whole
modules in `main.rs` (`preview`, `proxy`, `keyframes`, `filmstrip`,
`thumbnails`, `waveform`). The headless build compiles the monitor stack and
silences the warning instead of gating the code. `nle-core` exposes 694 `pub`
items; some are re-exported "just in case" and have no cross-crate caller.

This slice removes the allowances rather than suppressing them. It does not
change any command, key, wire shape or project file.

## Acceptance

- [x] `cargo clippy --locked --all-targets -- -D warnings` and
      `cargo clippy --locked -p nile --no-default-features --all-targets --
      -D warnings` are clean **without** the removed allowances.
- [x] `grep -r 'allow(dead_code)' crates --include='*.rs' | wc -l` is ≤ 10,
      and no `cfg_attr(not(feature = "tui"), allow(dead_code))` remains.
- [x] Every headless command that used a now-gated module still works:
      `nile cache prune --dry-run`, `nile edl`, `nile frames --help` and
      `nile report --help` at minimum (smoke-run the argv, not just compile).
- [x] The remaining `pub` items in `nle-core`/`nle-ffmpeg` are listed in
      `## Outcome` with either a cross-crate caller or a documented reason.
- [x] `cargo doc --locked --no-deps` with `-D warnings` is green.
- [x] Test totals are unchanged; no test was deleted to remove an allowance.

## Plan

1. **Session test API.** Move the six direct-only methods to a
   `#[cfg(test)]` extension block (`impl Session { … }`) or the test-support
   module from T2. Unit tests in `src/` can still call them; production code
   cannot. Keep the remote-refusal tests explicit.
2. **Headless modules.** Extract the cache-prune surface (`prune`, path
   helpers) into a small always-compiled module (e.g. `cache_prune.rs`), then
   gate `preview`, `proxy`, `keyframes`, `filmstrip`, `thumbnails` and
   `waveform` with `#[cfg(feature = "tui")]`. Remove the `cfg_attr` lines and
   prove the headless clippy run is clean. If a headless command genuinely
   needs a render helper, move that helper, not the whole module.
3. **Public API audit.** Build the caller list mechanically: grep
   `nle_core::` and `nle_ffmpeg::` uses in the other crates, plus the expert
   crates and docs examples. For every `pub use` in `nle-core/src/lib.rs`
   with no caller, demote to `pub(crate)` or delete; do the same for module
   `pub fn`s. Do not demote types that appear in serialized payloads or in
   the protocol crate's public signatures.
4. Re-run the headless commands from Acceptance, then the full gate.

**Rust teaching point:** `pub(crate)`/`pub(super)` as design tools; dead-code
warnings as feedback rather than noise; feature gating and the
`--no-default-features` build; the difference between "public for tests" and
"public API".

## Outcome

Landed on `refactor/api-surface` in three commits after the cache-prune batch:

- **Session surface.** `apply`/`undo`/`can_undo`/`edit_tracks` gated
  `all(test, tui)`; `redo`/`can_redo` deleted. `refresh`, `poll_remote`,
  `reset_history`, `set_histories` and the job methods are TUI-only and gated
  (`poll_remote` also `test`); the unused session `submit_job` is deleted.
  `AppliedIntent` loses `playhead`/`sequences`, which no caller read. The
  sidecar's serde-only `id`/`method` fields become `_id`/`_method` with
  `#[serde(rename)]`, so `deny_unknown_fields` still validates them without a
  dead-code allowance.
- **Monitor surface.** `still` and `stream` are TUI-gated (the stream module
  is `any(test, tui)` so its four unit tests still run headless); `windows`
  stays always compiled because `composite_segments`—and therefore bare
  `nile edl`—uses the same plan. Extend-mode previews, stills, the stream
  error and the progressive monitor builds are `any(test, tui)`; the two
  non-progressive wrappers are test-only. Still pruning moved to the
  always-on `cache_prune` module.
- **Facade.** 35 root `pub use`s with no caller were dropped (28 in
  `nle-core`, 7 in `nle-ffmpeg`): `Freshness`, `GroupChange`,
  `MediaGroupsChange`, `add_effect{,_on}`, `delete_clip_by_id`,
  `extend_gap_end`, `purge_stumps`, `EdlError`, the intent/approval/job
  constants and `PolicyEntry`, the `Otio*` types, `SequenceDiff`/`TrackDiff`,
  `FrameSource`/`FrameSpan`/`SourceSide`/`frame_edge`, `nominal_fps`,
  `TimelineError`, and ffmpeg's `DetectError`, `CompileError`,
  `compile_audio_only`, `compile_export_with_{gain,quality}`, `AudioSample`,
  `TrimError`. The 158 core and 39 ffmpeg root re-exports that remain all have
  a cross-crate caller; `TimeMapError`/`TimeSpan` stay exported only because
  they appear in `TimeMap`'s public signature (private `timemap` module).
  The dropped names keep their module paths (`nle_core::edit::…`), so internal
  and test callers are unaffected.

Verification: both clippy gates clean; `allow(dead_code)` is 5 grep hits (4
attributes: `Session::open`, the shared `PreviewBuild`, and the two test
harness `#![allow]`s) and no `cfg_attr(not(feature = "tui"), …)` remains.
Tests: 3,440 default / 645 headless integration / 746 default unit / 328
headless unit, 0 failed; `cargo doc --no-deps -D warnings` green. Smoke:
`nile cache prune --dry-run` printed every cache line, `nile edl` emitted the
black-gap + clip URL for a real project, `nile frames --help` and
`nile report --help` exited 0.
