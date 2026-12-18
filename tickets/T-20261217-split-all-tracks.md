kind: ticket
status: active
area: sequences
branch: feat/split-all-tracks
parent:
blocked-by:

# Cut every track at the playhead

## Context

`c` and `Action::Split { track, at }` cut only the active track's clip. A
multi-track edit (picture plus audio or overlays) wants one keystroke to cut
every track at the same playhead and get one undo entry. The cut must still
be a catalog action so the CLI, `:cmd`, the protocol and the TUI share it.

## Acceptance

- [ ] `edit::split_all(project, playhead)` snaps `at` once and splits every
      clip segment strictly under that time on every track (both halves keep
      at least one frame), allocating one fresh unique right-piece id per
      split from a single id cursor and emitting one `Batch`; tracks on a
      gap, transition, text, empty track, clip edge or sub-frame side are
      left untouched, and if no track can split it refuses with `NoClip`.
- [ ] `Action::SplitAll { at }` is catalog slot 35 (existing slots unchanged)
      with a sample action, `run_action` applies the batch as one undo entry,
      `reanchors` treats it as media-moving, and the TUI croc reaction is
      Snip/Snap like `Split`.
- [ ] `:split-all [--at T]` and `nile split-all --at T` parse to the same
      action (SPECS and CLI parity cases updated); the protocol gets the
      variant from the catalog with no parallel DTO.
- [ ] TUI Normal-mode `C` (Shift+C) runs `Action::SplitAll { at: app.playhead }`
      through `run_action`; a key-routing test asserts the action and that
      both tracks split, and `hints_for` advertises `C` within the six-row,
      <=76-column keys panel.
- [ ] Core tests cover two tracks split in one batch with unique ids, skip
      gap/transition/edge tracks, no-op refusal, and one undo; a CLI
      behaviour test runs `nile split-all --at` on two tracks; README names
      the command/key; full gate green.

## Plan

- Add `split_all` beside `split_on` in `edit/clip/split.rs`, reusing the same
  clip-left/right math and `replace_with_many`; factor the per-clip check so
  single split keeps its typed errors and all-track split skips non-clips.
  Use `IdCursor::new(project)` so multiple right halves cannot share an id.
- Add the catalog variant, `action_table!` row, parse verb, CLI clap
  subcommand, `SPECS`/`PARITY_CASES`, `reanchors`, croc mapping, and the TUI
  `C` arm plus hint. Keep `run_action`/notice/undo/playhead policy shared.
- Teach: one batch over a track-resolving helper keeps all-track operations
  atomic; the existing id cursor avoids duplicate ids that `next_clip_id`
  would hand out before the batch applies.

## Outcome
