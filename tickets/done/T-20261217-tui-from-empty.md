kind: ticket
status: done
area: mpv-ffmpeg
branch: feat/tui-from-empty
parent:
blocked-by:

# Open the TUI in a directory with no project or clips

## Context

`nile edit` refuses a directory without `nile.json` (`Project::load` returns
`NotFound`), and even an initialized empty project is refused by
`cmd_edit`'s "timeline is empty" guard. A user starting from nothing has to run
`nile init` and `nile add`/`nile import` before the TUI opens. The TUI already
tolerates an empty project and can import into the pool, so the startup path
should open an empty in-memory session lazily instead.

## Acceptance

- [x] `Session::open_or_new` attaches to a live server or loads the file as
      before, and on `ProjectError::NotFound` starts `Project::new()` in memory.
      An existing but invalid/unsupported project is still refused, and the
      strict loader/CLI commands keep refusing a missing file.
- [x] Opening a fresh directory writes no `nile.json` and no `view.json`; the
      first import/edit creates `nile.json` and the history sidecar through the
      existing save paths. `nile edit --dump` renders the same fresh project
      and creates no file.
- [x] `nile edit` no longer refuses an empty timeline; `preview::has_material`
      gates `start_preview`, so an empty timeline spawns no failing build and
      the status row reads `empty` instead of `loading`. Importing and
      inserting the first clip starts the preview through the normal edit path.
- [x] The first inserted video clip adopts both the sequence frame rate and its
      canvas size (rate and `VideoSettings`), matching `stage_clip`, and an
      existing rate/canvas is never overwritten. A `Project::new()` + pool
      insert + preview/export path can therefore work from nothing.
- [x] Tests: session open-or-new (fresh save + invalid file refused), core paste
      adoption (rate + canvas filled, existing canvas kept), TUI preview skip
      and status `empty`, pool insert fills a canvas-less sequence, fresh-dir
      `edit --dump`; README and `docs/cli.md` describe the lazy start.

## Plan

- Session: add `open_or_new` next to `open`; only `NotFound` falls back to an
  empty `Project::new()` with `Histories::default()`. Reuse the existing
  `from_histories` stamps (`None` for absent files) so the first save is a
  normal atomic create and the stale/foreign checks still work afterwards.
- Launcher: `cmd_edit` uses `open_or_new`; remove the empty-timeline refusal.
  Move the picture-material predicate to `preview::has_material` (clips or
  rendered text on a video track) and use it in `start_preview` and the status
  row. `--dump` uses a small load-or-new helper so diagnostics stay read-only.
- Model: extend `adopt_inserted_fps` to `adopt_inserted_format`, filling
  `fps` and `video` independently only while each is `None`; restore both when
  the paste batch fails. This mirrors `cmd::project::stage_clip`'s first-clip
  rule and lets a fresh sequence preview gaps/effects/export without `NoSize`.
- Teach: an `Option` field is "unset" until the first defining clip fills it;
  `matches!` on an exhaustive enum distinguishes picture material from gaps;
  a lazy session is just a normal `Session` whose file stamps start at `None`.

## Outcome

- Branch `feat/tui-from-empty` from `main` (`ee5852c7`); commits `ddb19a5f`
  (core first-clip canvas adoption), `c0bd92d0` (TUI/session/preview empty
  start + tests), `3e0362e5` (docs/ticket) and `dc08f5cb` (review fixes + this
  ticket update); merged to `main` by the following merge commit.
- `Session::open_or_new` (TUI-only, `cfg(any(test, feature = "tui"))`) loads or
  starts an empty `Project::new()` on `ProjectError::NotFound`; invalid
  projects still fail. `cmd_edit --dump` uses `load_or_new_project` and stays
  read-only. `cmd_edit` drops the empty-timeline bail; `preview::has_material`
  gates `start_preview` and the status row's `empty` state; the live launcher
  sets the import hint for an empty timeline. `save_session_state` skips
  writing `view.json` until the project file exists; the session lock still
  creates `.nile/project-<file>/` on launch.
- Core: `adopt_inserted_fps` → `adopt_inserted_format`, filling an unset
  `fps` and `VideoSettings` independently from the first inserted video clip
  and restoring both when the paste batch fails (sync + range pastes share it).
- Tests: core paste adoption (rate/canvas filled, existing canvas kept), session
  open-or-new (fresh save creates file/history; invalid file refused), TUI
  preview skip, status `empty`, pool insert fills canvas, unsaved session
  writes no view state, `preview::has_material`, fresh-dir `edit --dump`.
  Existing motion/pool tests now seed their project file because view-state
  persistence requires one.
- Review (`nile-review`): fixed status precedence so an emptied timeline reads
  `empty` even when mpv still holds the last frame; `has_material` now counts a
  transition-only track; added tests for existing-fps canvas adoption, canvas
  rollback on refused paste/range paste, the live empty-timeline import hint,
  a foreign project created after `open_or_new` refused as stale, and saved
  session view-state persistence; `Session` module doc names `open_or_new`.
- Verified: `cargo fmt --all`; `CHECK_SKIP_INSTALL=1 scripts/check.sh` green,
  **4,055 passed, 0 failed, 0 ignored** (includes headless
  `--no-default-features` run, clippy, rustdoc, budgets, tickets, demo).
- Residual risk: opening an untouched fresh TUI leaves the empty
  `.nile/project-<file>/` directory from the lock, and view state only persists
  after the project exists; zoom/pool marks made before the first edit are
  dropped on exit by design. Deleting all clips leaves mpv holding the old
  frame until the next preview loads, while the status row reads `empty`.

