kind: todo
status: active
area: sequences
branch: refactor/track-sync-lock
parent:
blocked-by:

# Per-track sync lock

## Context
`PLAN.md`'s open decision: the first video track is always the master, so an
overlay/audio track cannot opt out of its ripple. Add the opt-out without
weakening the master rule.

## Acceptance
- [x] A track flag is serialized and clamped; ripple follows it; a behaviour
  test covers opt-out and the default.

## Outcome

Project v27 adds `Track.sync` (serde default **true**): a non-base track with
`"sync": false` keeps its own time when the base video track changes length.
`clamp_project` forces the first video track back on, so the master rule is
intact even for a hand-edited file. `ripple_other_tracks` and the shrink loop
skip opted-out tracks; a default track still follows.

- `timeline::track::tests::sync_defaults_true_and_round_trips_false` pins the
  missing-field default and the explicit false.
- `action::tests::run::sync::a_sync_off_track_keeps_its_own_time` and
  `clamp_forces_the_base_video_track_back_on` cover the model; the existing
  `a_ripple_insert_shifts_every_track` stays the default case.
- `behaviour_sync.rs` drives the CLI on two tracks: the default track ripples,
  the sync-off track’s segments stay byte-identical after `nile gap --at 1`.
- `nile project migrate` now accepts v25 **and** v26 (the v26 path strips the
  missing field in its fixture, writes v27 with `sync: true`, and keeps a
  `.v26.bak`), and the version prose, help, wire catalog (`project_version: 27`)
  and `Track.sync` payload are updated.
- A clamp repair is a model write: `clamp_project` returns a note and
  `Document::save` bumps the revision; `a_base_sync_repair_...` pins it.
  `Project::validate` refuses a persisted base `sync:false`
  (`ProjectError::BaseTrackSync`), so a hand-edited master opt-out is a clear
  load error rather than an inert flag.

Not done: no CLI/TUI toggle yet — the opt-out is project state set in
`nile.json` (documented in `docs/pitfalls/sequences.md`); adding a catalog
action can follow if the workflow needs it.

Verified: the new unit/behaviour tests, both clippy gates, version-check, the
wire catalog, and the full gate (**3,582 passed**, 2,910 default / 672
headless). The wire snapshot was re-captured for the v27 payload.
