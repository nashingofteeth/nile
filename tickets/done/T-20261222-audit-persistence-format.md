kind: ticket
status: done
area: tooling
branch: fix/audit-persistence-format
parent:
blocked-by:

# Audit fixes: persistence and format-adoption history

## Context

Fresh audit pin `d74939b9` findings in persistence/history:

- S02 F01.1: `Project::save` never checks `self.version == PROJECT_VERSION`, so a deserialized old-version project can be written as an unloadable file.
- S02 F01.2: `nile edit --dump` uses `Histories::load(...).unwrap_or_default()` instead of `load_without_migration`, ignoring a legacy adjacent sidecar and swallowing corrupt/old-layout errors.
- S02 F01.4: at an accepted extreme fps, the one-frame inset overflows, so `last_frame_of` falls back to `end` and save writes `playhead == timeline.end()`.
- S04 F03.1/F03.2: `apply_adopting_format` restores adopted fps/canvas only on `Err`, leaving a clamped-away paste mutation unrecorded; and adopting format after `History::apply` snapshots `before` makes prior off-grid clips clamp outside undo, breaking redo after save.
- S04 F03.3: `Document::set_sequence` adopts fps/canvas without clamping pre-existing clips or recording/re-baselining, making prior history un-undoable after save.
- S04 F03.4: `apply_intent_inner` does not defer annotation drops during its action loop, unlike `Document::edit_actions`.

## Acceptance

- [x] `Project::save` refuses a wrong project version with `ProjectError::Version` before writing; saved files always load.
- [x] `edit --dump` reads the same legacy/current history via `load_without_migration` and does not migrate on read.
- [x] `last_frame` never overflows to `timeline.end()` at accepted frame rates; extreme-rate save clamps below `end`.
- [x] Format adoption is atomic with history: a dropped paste leaves fps/canvas unchanged; adopted format clamps pre-existing clips in the recorded before state (undo/redo survive save); `set_sequence` adopts without breaking prior undo history.
- [x] An intent action batch defers annotation drops like `edit_actions`.
- [x] Focused tests plus full `scripts/check.sh` pass; review clean.

## Plan

- Validate `self.version` in `Project::save`.
- Route dump history load through `load_without_migration`.
- Compute `last_frame_of` with checked/graceful fallback below `end` at the extreme accepted rate.
- Make format adoption and `Document::set_sequence` clamp or re-baseline consistently before recording history, or roll back when paste becomes a no-op.
- Defer annotations around `apply_intent_inner`'s action loop and restore the flag.
- Teach: a save/history boundary is atomic; if an input can change the model's meaning, the clamped pre-state must be the recorded state and rollback must cover "no-op" success too.

## Outcome

## Outcome

Implemented on `fix/audit-persistence-format` across `4d677067`, `13d9bd08`, `4133d444`, `f5cdce70`, `67076d66`:

- `Project::save` checks `self.version == PROJECT_VERSION` before writing (`ProjectError::Version`), so a deserialized old-version object cannot produce an unloadable file.
- `nile edit --dump` loads history through `Histories::load_without_migration` and propagates corrupt/old-layout errors, reading legacy adjacent sidecars without migrating.
- `last_frame_of` reduces the exact frame inset in i128 and uses a bounded Stern-Brocot predecessor strictly below `end` when no exact finite rational fits, never storing `playhead == end` at extreme accepted fps.
- Format adoption clamps pre-existing clips before the new edit snapshot, re-anchors or drops live timeline annotations, updates/rescales recorded history snapshots (tracks, annotation lists and playhead frames) under the adopted grid, reports clamp warnings, and rolls back fps/canvas/tracks/annotations/history on refusal or clamp-dropped paste.
- `Document::set_sequence` clamps and moves history snapshots onto the adopted grid; invalid committed history is discarded, while open action-batch entries are clamped and preserved so the batch remains one undo step. A failure to preserve an in-flight batch entry rolls the edit back with a history error.
- Recorded annotation lists are validated per state: TrackChange lists use the changed track's own clamped before/after spans plus global spans for other tracks; TracksChange uses its own full clamped before/after track lists; Change::Annotations uses the cross-state span union, preserving cross-track and later-split history without keeping invalid anchors.
- `Document::apply_intent_inner` defers annotation drops around its action loop, clears the flag, and validates before grouping.
- Also corrected stale `Project::adopt_inserted_fps` wording in `docs/pitfalls/sequences.md`.

Review history: first pass found six findings (playhead frame rescaling, live/recorded annotation invalidation, rebaseline batch-state loss, clamp warning loss, exact fallback rational); second pass found three (cross-track annotation history, historical annotation filtering across later splits, mid-batch rebaseline grouping); third pass found one (per-side annotation validation across a speed change). All were fixed and the final review on `67076d66` returned no findings.

Verification: `CHECK_SKIP_INSTALL=1 ./scripts/check.sh` passed all budgets/standards/docs/version/ticket checks, 17 visual tests, 47 script tests, clippy default+headless, rustdoc, **4,399 tests** (3,529 default + 870 headless; 0 failed/ignored), release build and demo. Local shellcheck is unavailable and skipped; CI runs it strictly.

Deferred: no in-repo test exercises the `clamp_snapshots` in-flight-batch failure rollback path in `apply_adopting_format`; the stale docs finding is fixed.
