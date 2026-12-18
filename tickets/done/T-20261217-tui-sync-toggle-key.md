kind: ticket
status: done
area: sequences
branch: feat/tui-sync-toggle-key
parent:
blocked-by:

# A TUI key toggles the active track's sync flag

## Context

Toggling a track's base-ripple sync is command-only: `:track sync N on|off`
(`Action::TrackSync`) turns `Track.sync` off/on, and `:track ls` shows
`(sync off)`, but Normal mode has no key for it. In a multi-track edit the
user has to type the command or remember the active track's index. The model
already owns the action, its undo entry, the master-track refusal and the
`synced`/`sync off` notice; only a Normal-mode key and its hint are missing.

## Acceptance

- [x] A free Normal-mode key (`a`) toggles the active track's `Track.sync`
      through `run_action` with `Action::TrackSync { track: app.active(),
      sync: !current }`: pressing it flips the flag, sets the existing notice
      and is one undo entry; pressing it again restores the flag. The key
      does not collide with an existing binding (avoid `Ctrl-s`: terminal flow
      control) and is fixed in the parsing/key test.
- [x] Pressing it on the base video track shows the existing master refusal
      notice and changes nothing; on a non-base video or audio track it
      flips `sync` and leaves the playhead put.
- [x] A TUI key-routing test asserts the `TrackSync` action and flag flip for
      the active track (both directions), the master refusal, the undo
      round-trip and the unchanged playhead.
- [x] `hints_for` advertises the key within the six-row/≲76-column keys panel
      (reflow the `edit`/`tracks` lines if needed);
      `crates/nle-cli/src/tui/tests/render/hints.rs` still passes.
      `README.md` names the key next to `:track sync N off` (added by the
      integrator in the close commit).

## Plan

- Pick the key at claim time from the free Normal-mode characters (a plain
  unshifted or shifted char that needs no terminal modifier; include it in
  `keys/mod.rs` beside the `t`/`T` track keys). Read the active track's
  `sync` from `app.project.timeline.track(app.active())`, invert it and call
  `run_action`; the model's `Project::validate`/`track_sync` path owns the
  refusal, undo and message, so no new `Action` variant or model change is
  needed and the key stays a thin translation layer.
- Do not add a second notice for the refusal: `run_action` already reports
  it. `TrackSync` is not a media reanchoring action, so the playhead rule is
  covered by one assertion in the routing test.
- Update `hints_for` (single source of mode hints) and the README key line;
  keep the hint sheet within six rows on an 80-column terminal (the tests
  count rendered rows at 76 columns and cap the panel at six).
- Teach: a key is a front-end mapping onto a catalog `Action`, so undo,
  provenance and playhead policy come for free; the hint sheet is generated
  from `hints_for`, and its width test is what keeps a new hint from wrapping
  the panel away.

## Outcome

- Branch `feat/tui-sync-toggle-key`; claim merge `2e63af88` on `main`, feature
  commit `5bae2085`, plus this close commit (which also adds the README key
  line).
- Key chosen: `a` (plain unshifted Normal-mode char, no terminal modifier,
  free in Normal mode; it is still panel-local `a` in pool/markers/sequences/
  key editors). It is mapped beside `t`/`T` in
  `crates/nle-cli/src/tui/keys/mod.rs`.
- Implementation: `active_track_sync_action(app)` is the pure decide step
  (reads `app.project.timeline.track(app.active())`, inverts `sync`) and
  returns `Option<Action::TrackSync>`; the key calls `run_action` with it, so
  no new `Action` variant/model change and the model owns the flag flip,
  notice, one-entry undo and master refusal. `hints_for` puts `a sync` on the
  tracks line; to stay within six rows/76 columns `q quit` moved to the end of
  the effects line and `c/s/e/o add/edit` became `c/s/e/o form` (same keys,
  both lines exactly 76 columns).
- Tests: `tui::tests::keys::a_toggles_the_active_tracks_sync_flag` asserts
  the exact `TrackSync` action for active video/audio/master tracks, both
  flip directions, the audio active-track case, the master refusal notice
  with no history entry, undo walking both presses back, and the unchanged
  playhead. `tui::tests::render::hints` (8 tests) passes; focused key test
  passed.
- Verified: `cargo fmt --all`; `scripts/line-budget.sh` ok;
  `scripts/complexity-budget.sh` ok (39 entries);
  `CHECK_SKIP_INSTALL=1 scripts/check.sh` green, **4,004 passed, 0 failed,
  0 ignored** across the gate's test binaries (including clippy, rustdoc,
  budgets, tickets, demo).
- Residual risk: hint wording on the effects line changed slightly
  (`add/edit` -> `form`) to free the column budget; `a` remains a panel-local
  key elsewhere by mode dispatch.
