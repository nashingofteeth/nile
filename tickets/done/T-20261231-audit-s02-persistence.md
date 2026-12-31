kind: ticket
status: done
area: tooling
branch: fix/audit-s02-persistence
parent:
blocked-by:

# Fix S02 persistence and sequence-setting audit findings

## Context
The audit of slice S02 found seven persistence/sequence-setting issues:
`Document::save` clamps clips in every sequence but leaves timeline
annotations stale (F01.1); `History::apply` records un-clamped before snapshots
of loaded off-grid clips so undo/save/redo loses the match (F01.2);
`Session::set_audio` already saves the pair but the TUI saves it again (F01.3);
`nile project migrate` rewrites/clamps without bumping the revision (F01.4);
`Project::set_fit` ignores the derived-sequence origin spec (F01.5);
TUI `select_sequence` mutates the stored playhead before validating the target
id (F01.6); and clearing the register ignores non-NotFound removal failures
(F01.7).

## Acceptance
- [x] `Document::save` reconciles timeline annotations (re-anchor or drop) in
      every sequence after clamping; guard
      `save_clamp_reanchors_or_drops_timeline_annotations`.
- [x] `History::apply` records clamp-consistent before/after snapshots across
      tracks/sequences so undo+save keeps redo; guard
      `undo_save_keeps_redo_after_restoring_a_loaded_off_grid_clip`.
- [x] TUI `:sequence audio` and the settings normalize toggle refresh the
      monitor without a second save; guard
      `sequence_audio_writes_the_pair_once`.
- [x] `project migrate` bumps the revision when it rewrites/clamps; guard
      `migrate_bumps_revision_when_it_rewrites_or_clamps`.
- [x] `Project::set_fit` records a derived sequence override in its spec;
      guard `set_fit_records_a_derived_sequence_override`.
- [x] A refused TUI sequence switch leaves the stored playhead unchanged; guard
      `a_refused_switch_leaves_the_stored_playhead_unchanged`.
- [x] Clearing a register propagates non-NotFound removal errors; guard
      `clearing_a_register_reports_a_removal_failure`.
- [x] Focused tests, affected suites, fmt, budgets, standards, tickets check
      and `git diff --check` pass; branch quick gate passes.

## Plan
- Reconcile each clamped sequence in `clamp_project_all` with the existing
  `reanchor_timeline` undo rule, and clamp recorded before snapshots with the
  same track clamp helper so `Change` snapshots are fixed points of save
  (Rust concept: one canonical normalization path, no parallel rules).
- Share the post-save monitor refresh in the TUI, validate the target sequence
  before mutating session state, and propagate non-NotFound removal errors.
- Bump the revision in the one migration rewrite path; pin fit in the derived
  spec like audio-source/preset; add one focused guard per finding.

## Outcome
Landed on `fix/audit-s02-persistence` in `dd8da033..8e3acf96` plus the docs/ticket
close commit:
- `dd8da033` `fix(core): keep saved annotations and undo snapshots clamp-consistent`
  (F01.1/F01.2). `clamp_project_all` reconciles changed sequences'
  timeline annotations with `reanchor_timeline`; `Document::save` clamps
  recorded snapshots across every sequence stack (including rate-less
  sequences) against the saved model. Keeping the clamp at save time
  preserves exact/lossless pre-edit history and the undoable `PurgeStumps`
  drift repair instead of rewriting `History::apply` snapshots.
- `e0642942` `fix(core): pin set_fit in a derived sequence's origin spec`
  (F01.5).
- `26213828` `fix(store): report register clear removal failures` (F01.7).
- `494e0a2b` `fix(tui): save sequence audio once and validate switches first`
  (F01.3/F01.6). Added a test-only `Session::save_pairs` counter for the
  single-pair guard.
- `180b47dd` `fix(cli): bump revision when project migrate rewrites or clamps`
  (F01.4).
- `85cd8a92` `fix(core): skip history annotation filtering when save clamp is a no-op`
  (regression follow-up). `History::clamp_snapshots` now filters recorded
  annotations only when geometry or the grid actually changed, so saving a
  deferred action batch no longer rewrites repaired annotation snapshots
  outside its undo stack.
- `277bcd56` `fix(core): retain grouped batch annotations on save clamp`
  (review F01.2). Grouped deferred batches keep their transient annotation
  snapshots when save clamps recorded geometry; guard
  `kumquat_batch_undoes_after_an_off_grid_save_clamp`.
- `17bf2e7a` `fix(cli): persist clamped history on project-only saves`
  (review F01.1). `Session::save_project` and raw `save_with_guard` persist
  an existing clamped sidecar without creating one when absent; guard
  `playhead_save_persists_clamped_history_sidecar`.
- `e85e33e3` `docs(core): clarify set_fit derived-spec pin semantics`
  (review F01.3).
- `849e8d4e` `fix(cli): cover legacy history sidecars in raw save guards`
  (final review F01.1). `WriteGuard` stamps/checks the legacy adjacent
  sidecar too, and `save_with_guard` loads/clamps/commits it through the
  current path without creating a sidecar when none exists; guard
  `raw_save_with_guard_persists_a_legacy_sidecar`.
- `fd5b0875` `fix(cli): stale-check legacy history sidecar in sessions`
  (final review F01.1). Session stamps the legacy adjacent sidecar on
  load/reload, compares it in `changed_on_disk`/`ensure_history_current`
  and rolls back the stamp on pair failure, so a foreign legacy edit or
  creation refuses before writing or shadowing; guard
  `a_foreign_legacy_history_write_is_stale`.
- `f6d2256b` `fix(tui): watch legacy history and clipboard sidecars`
  (final review F01.1). TUI `Seen` stamps/checks current and legacy history
  and clipboard paths, `foreign_file` names the actual legacy file, and
  reload adopts it; guards `a_foreign_legacy_history_write_is_seen_and_adopted`
  and `a_foreign_legacy_register_write_is_seen`.
- `d680fffb` `test(tui): prove legacy history adoption uses the sidecar stack`
  (review follow-up). Seed the foreign legacy sidecar with depth 2 and an
  `added track` entry instead of depth 0, and assert reload adopts both; move
  the legacy watcher tests to `sync_legacy.rs` for the line budget.
- `c3cb2e1d` `fix(tui): make refused audio commands leave the cursor unchanged`
  (review F01.2). A shared `set_audio_and_refresh` helper snapshots/restores
  the direct document and live cursor on refusal, and only moves the remote
  server cursor after audio succeeds; guards
  `a_refused_audio_command_leaves_the_stored_playhead_unchanged` and
  `a_refused_remote_audio_command_leaves_the_stored_playhead_unchanged`.
- Deferred: the older `.nile/<stem>/history.json` layout remains refused on
  load (never read) and is not stamped by guards.
- Docs updated in `docs/pitfalls/annotations.md` and
  `docs/pitfalls/sequences.md`; fit tests moved to
  `crates/nle-core/src/project/tests/fit.rs` to stay within the line budget.

Focused guards: each of the seven named guards passed individually (7 × 1
passed; 0 failed). Affected suites: `nle-store --lib` 167 passed,
`nle-core --lib` 1129 passed, `nile --bin nile` 1038 passed; selected
integration suites `behaviour_annotation` 19, `behaviour_fit` 4,
`behaviour_history` 15, `behaviour_project` 22, `behaviour_sequence` 14 and
`hostile_load_invariants` 2 (76 passed, 0 failed). `cargo fmt --all`,
`scripts/line-budget.sh`, `scripts/complexity-budget.sh`,
`scripts/standards.sh`, `scripts/doc-budget.sh`, `scripts/tickets.sh check`
and `git diff --check` passed. Follow-up fix verification: `behaviour_action_batch`
9 passed; `nle-store --lib` (including `document_persist` 33) 167 passed;
`nle-core --lib` (including `edit::tests::history` 60) 1129 passed; fmt,
budgets, standards, tickets check and `git diff --check` passed.

- Quick gate (`scripts/check.sh --quick`): 5,088 passed, 0 failed, 0 ignored.
  Full gate runs on merged `main`; no push or merge on the branch.
- Review follow-up verification: `playhead_save_persists_clamped_history_sidecar`
  1 passed (`sync_persistence` 10); `kumquat_batch_undoes_after_an_off_grid_save_clamp`
  1 passed (`behaviour_action_batch` 10); fit tests 2 passed; `nle-store --lib`
  167 passed; `nle-core --lib` 1129 passed; `nile --bin nile` 1039 passed;
  `behaviour_edit` 19, `behaviour_history` 15, `behaviour_project` 22,
  `behaviour_sequence` 14 all passed; fmt, budgets, standards, tickets check
  and `git diff --check` passed.
- Final review verification: `raw_save_with_guard_persists_a_legacy_sidecar`
  1 passed; `nle-store --lib` 167 passed; `nle-core --lib` 1129 passed;
  `nile --bin nile` 1040 passed; `behaviour_action_batch` 10,
  `behaviour_history` 15, `behaviour_import` 22, `behaviour_project` 22,
  `behaviour_sequence` 14 all passed; fmt, budgets, standards, tickets check
  and `git diff --check` passed.
- Final session-staleness verification:
  `a_foreign_legacy_history_write_is_stale` 1 passed (`save_guard` 2);
  `nle-store --lib` 167 passed; `nle-core --lib` 1129 passed;
  `nile --bin nile` 1041 passed; `behaviour_action_batch` 10,
  `behaviour_history` 15, `behaviour_import` 22, `behaviour_project` 22,
  `behaviour_sequence` 14 all passed; fmt, budgets, standards, tickets check
  and `git diff --check` passed.
- Final TUI legacy-watch verification:
  `a_foreign_legacy_history_write_is_seen_and_adopted` 1 passed (`sync` 28),
  `a_foreign_legacy_register_write_is_seen` 1 passed, `sync_persistence` 10
  passed, `nle-store --lib` 167 passed, `nile --bin nile` 1043 passed; fmt,
  budgets, standards, tickets check and `git diff --check` passed.
- Final TUI audio-refusal verification:
  `a_refused_audio_command_leaves_the_stored_playhead_unchanged` and
  `a_refused_remote_audio_command_leaves_the_stored_playhead_unchanged`
  2 passed (`command::audio`), `sequence_audio_writes_the_pair_once` 1
  passed, TUI `sync*` filter 38 passed (`sync_legacy` 2), `nile --bin nile`
  1045 passed; fmt, budgets, standards, tickets check and `git diff --check`
  passed.
