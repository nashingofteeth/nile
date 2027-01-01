kind: ticket
status: done
area: sequences
branch: feat/nested-sequences
parent:
blocked-by:

# Nested sequences

## Context
A sequence is a set of segment tracks; a sequence cannot appear as a segment of
another, and OTIO nested tracks are skipped with a warning. This is a model
change (id space, clamping, undo), not a UI toggle.

## Plan
Add `Segment::Sequence(NestedSequence { id, sequence, sequence_in, sequence_out })`
with the parent sequence's segment id space, target/window/self/cycle validation,
children-first clamping through `clamp_project_all` (and history snapshot clamps),
and existing temporal edit/undo paths (`Atom::Sequence`). Unsupported render,
export, preview and proxy paths refuse with typed errors; OTIO import warns
deliberately on nested tracks and OTIO export reports a lossy same-length gap.
Bump project/history schemas to v38/v41 with explicit migration and guards.

## Acceptance
- [x] Nesting is representable and clamped; undo/history covers a nested edit.
- [x] OTIO maps nested tracks or refuses them with a deliberate warning.

## Outcome
Implemented in `b75327f3` with docs/standards/ticket in this final commit.
`Segment::Sequence` validates target existence, self/cycles, positive bounded
windows and duplicate ids; clamping runs after track clamps children-first over
the sequence table and history snapshots carry `Atom::Sequence`. Nested
segments trim/split/ripple/delete/yank/paste/undo and refuse effects, speed,
transitions and extend typed; export/preview/proxy refuse typed; TUI draws a
blue band; report skips nested spans; OTIO import warns on nested Track/Stack
and export emits a lossy gap warning with strict refusal. Project v38/history
v41 include explicit v37→v38 migration. Guards cover model validation/clamping,
edit/undo, project/history sidecars, OTIO, ffmpeg and preview/proxy refusal.
Review follow-up: children-first clamping re-snaps parent nested windows
after the child-end clamp (idempotent save-stable clamping and history
snapshots); shortening a nested target refuses typed
`EditError::NestedTargetShrink` naming parent/segment/target; docs/PLAN/
standards version drift synced. Not done: nested rendering/flattening and
CLI/TUI creation commands are deliberately out of scope; `add_nested_on` is
the model edit API.
Second review follow-up: all `History` edit paths (`edit_tracks`, track
rm/purge-stumps, `set_audio`) route through nested target bounds validation so
shortening a referenced sequence refuses typed `EditError::NestedTargetShrink`
and rolls back; PLAN sidecar summary includes `Atom::Sequence`; track index
docs mention nested sequences.
- Quick gate (`scripts/check.sh --quick`): 5,205 passed, 0 failed, 0 ignored.
