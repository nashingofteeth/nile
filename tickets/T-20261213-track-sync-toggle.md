kind: ticket
status: active
area: sequences
branch: feat/track-sync-toggle
parent:
blocked-by:

# `track sync` toggle in the CLI and TUI

## Context
Project v27 added `Track.sync`, but the only way to set it was a hand edit.
Expose it through the one action catalog so `nile track sync N on|off` and
`:track sync N on|off` share the parser, history and the TUI. The first video
track stays the master (`BaseTrackSync`).

## Acceptance
- [x] `Action::TrackSync` is a catalog slot with a `:cmd` spelling and a wire
      sample; CLI and `:cmd` parse the same `track sync N on|off`.
- [x] A non-base track toggles and undo/redo restores the flag; the base
      refuses `off`.
- [x] `nile track ls`/`:track ls` show `sync off`; a TUI command test covers
      the toggle.
- [x] AGENTS/README/docs name the toggle; snapshots are re-captured.

## Outcome

One commit: `Action::TrackSync { track, sync }` is catalog slot 30 with the
wire sample `track_sync`, and `parse_track` accepts `track sync N on|off` for
both the CLI and `:cmd`. The runner uses `edit_tracks`, so a toggle is one
undoable track-list change and redo restores it; the base video track's `off`
is refused by the existing `BaseTrackSync` validation (and clamped on save).

`nile track ls`/`:track ls` append `(sync off)`; `nile track sync 2 off` and
`:track sync 2 off` toggle, and `:track sync 1 off` reports the master refusal.
AGENTS.md (approved) and README now name the toggle. The T1 wire/help/`:cmd`
snapshots were re-captured (new action, track subcommand and paths).

Review follow-ups: an idempotent `track sync N on` now reports `changed:false`
and records nothing; the mute/remove docs sit on the right helpers; the
unknown-subcommand/usage text lists `sync`; help strings and snapshots say
`sync`; `docs/pitfalls/sequences.md` names the command; `behaviour_sync` drives
`nile track sync 2 off` end-to-end and the master refusal; parse refusals are
pinned in `parse_track.rs`.

Verified: action run/undo/base-refusal, parse, CLI reachability and TUI command
tests; the reanchor table; snapshots; quick gate **3,590 passed** (2,915
default / 675 headless). `run_action`'s mute/sync bodies moved to helpers so
the complexity ratchet stays green; AGENTS stayed at its 250-line budget.
