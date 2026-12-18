kind: ticket
status: done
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

- [x] `edit::split_all(project, playhead)` snaps `at` once and splits every
      clip segment strictly under that time on every track (both halves keep
      at least one frame), allocating one fresh unique right-piece id per
      split from a single id cursor and emitting one `Batch`; tracks on a
      gap, transition, text, empty track, clip edge or sub-frame side are
      left untouched, and if no track can split it refuses with `NoClip`.
- [x] `Action::SplitAll { at }` is catalog slot 35 (existing slots unchanged)
      with a sample action, `run_action` applies the batch as one undo entry,
      `reanchors` treats it as media-moving, and the TUI croc reaction is
      `Snap` like `Split`.
- [x] `:split-all [--at T]` and `nile split-all --at T` parse to the same
      action (SPECS and CLI parity cases updated); the protocol gets the
      variant from the catalog with no parallel DTO and the parity snapshots
      were recaptured.
- [x] TUI Normal-mode `C` (Shift+C) runs `Action::SplitAll { at: app.playhead }`
      through `run_action`; a key-routing test asserts the action and that
      both tracks split, and `hints_for` advertises `c`/`C` within the
      six-row, <=76-column keys panel.
- [x] Core tests cover two tracks split in one batch with unique ids, skip
      gap/edge tracks, no-op refusal, and one undo; `behaviour_edit` runs
      `nile split-all --at` on two tracks; README and `docs/cli.md` name the
      command/key; full gate green.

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

- Branch `feat/split-all-tracks`; commits `d66ce563..761c7209`, close
  `1105fbe8`, and review-fix `b52d5af1` plus this docs note.
- `edit::split_all` (beside `split_on` in `edit/clip/split.rs`) splits every
  clip strictly under the snapped playhead across all tracks in one batch
  with one `IdCursor` for right-side ids, skipping gaps/transitions/text/
  edges/sub-frame sides and returning `NoClip` when nothing splits.
- Catalog slot 35 `Action::SplitAll { at }`; run_action `run_split` helper
  keeps `run_action` within its complexity budget; `:split-all`, CLI
  `nile split-all --at`, parity snapshots, `reanchors`, croc `Snap`, TUI `C`
  key, hints reflow (`c split · C all` / `s seq`), README and `docs/cli.md`
  updated. No model/history version bump.
- Review findings F01.1-F01.4 folded in `b52d5af1`: transition/text/empty/
  sub-frame skip coverage, croc/playhead/undo tests, `NoFps` propagation, and
  `:split-all` in `:help`/Command hints with recaptured `cmd-help.txt`.
- Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh` green (all test binaries,
  clippy, rustdoc, budgets, tickets, demo).
