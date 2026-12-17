kind: ticket
status: active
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

- [ ] A free Normal-mode key toggles the active track's `Track.sync` through
      `run_action` with `Action::TrackSync { track: app.active(), sync:
      !current }`: pressing it flips the flag, sets the existing notice and
      is one undo entry; pressing it again restores the flag. The key does
      not collide with an existing binding (avoid `Ctrl-s`: terminal flow
      control) and is fixed in the parsing/key test.
- [ ] Pressing it on the base video track shows the existing master refusal
      notice and changes nothing; on a non-base video or audio track it
      flips `sync` and leaves the playhead put.
- [ ] A TUI key-routing test asserts the `TrackSync` action and flag flip for
      the active track (both directions), the master refusal, the undo
      round-trip and the unchanged playhead.
- [ ] `hints_for` advertises the key within the six-row/≲76-column keys panel
      (reflow the `edit`/`tracks` lines if needed); `README.md` names it next
      to `:track sync N off`; `crates/nle-cli/src/tui/tests/render/hints.rs`
      still passes.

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
