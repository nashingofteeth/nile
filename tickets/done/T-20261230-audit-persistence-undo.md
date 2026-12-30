kind: ticket
status: done
area: sequences
branch: fix/audit-persistence-undo
parent:
blocked-by:

# Harden persistence ordering and undo boundary handling

## Context
The 2026-12-30 audit found persistence/undo gaps: init saved before dropping
the sidecar and ignored removal errors (S02 F02.3); raw CLI commands wrote
project and history as two independent saves without rollback (S02 F02.4);
`default --unset` ignored config removal errors (S02 F02.5); `PurgeStumps`
and `History::apply` validated annotations during a deferred batch (S04
F04.1/F04.2); neighbour repair only compared segments and missed a repaired
master-sync flag (S04 F04.3); and `sequence.audio` mapped save failures to
invalid params, skipped poisoning, and saved twice (S09 F01.1).

## Acceptance
- [x] `save_and_reset_history` resets/removes the sidecar before saving and
      propagates sidecar removal errors; a failed reset leaves the old project
      and stacks untouched.
- [x] Raw CLI paired saves check both stamps before writing, roll the project
      bytes back if the history write fails, and use the shared helper for
      add/import/sequence/group writes.
- [x] `save_default_project(cwd, None)` propagates config removal failures
      other than NotFound.
- [x] Deferred batches validate without annotations in `PurgeStumps` and the
      `History::apply` empty-batch path; `repaired_neighbour` detects any
      neighbour track change (including master sync) and records
      `Change::Tracks`.
- [x] `sequence.audio` classifies model validation as invalid params, save
      failures as internal poison, and removes its redundant second save.
- [x] Store/core/CLI/serve guards cover reset failure rollback, paired save
      rollback, default unset error, deferred annotation no-op, sync repair
      undo, and sequence audio poison; docs/PLAN/ticket current; quick gate
      passes.

## Plan
- Propagate `remove_sidecar`/`reset_history` errors and reorder init.
- Add `save_project_and_history_with_guard` using the existing project-byte
  snapshot/restore helpers; replace raw paired writes.
- Use `validate_without_annotations` when `History` defers annotations; compare
  whole neighbour tracks in the repair check.
- Classify `Session::set_audio` errors in serve and drop the second save.

## Outcome
- Branch `fix/audit-persistence-undo`, commit `83329506`.
- `save_and_reset_history` resets/removes the sidecar before saving and
  propagates removal errors; `DocumentStore::reset_history` and
  `HistoriesStore::remove_sidecar` now return `io::Result`.
- Raw paired CLI saves use `save_project_and_history_with_guard`, which checks
  both stamps, rolls back project bytes on history failure, and is used by
  add/import/sequence/group writes. `default --unset` propagates removal errors.
- Deferred batches validate without annotations (`PurgeStumps` and
  `History::apply` empty path); neighbour repair compares whole tracks and
  records `Change::Tracks` for master-sync repairs; `sequence.audio`
  classifies edit errors as invalid params and save failures as poison without
  a second save; `create_private_dir` reconciles mount EPERM with the privacy
  rule (see re-review below).
- Tests: store reset rollback/paired save/default unset/permission refusal,
  core deferred annotation no-op and sync-repair undo recording, CLI paired
  save and serve `sequence.audio` poison tests.
- Review follow-ups: init snapshots/restores history sidecars if the project
  save fails after reset; paired-save rollback only restores while the project
  stamp is still ours; `remove_sidecar` removes the current sidecar last and
  rolls back earlier removals on a legacy failure; deferred-validation test
  files moved to `PITFALLS.annotations.008`; `apply_multi_track` uses the
  shared `validate_history` helper.
- Docs/PLAN/ticket updated (`docs/pitfalls/protocol.md`,
  `docs/pitfalls/sequences.md`, `docs/standards.toml`).
- Quick gate (`scripts/check.sh --quick`): 4,955 passed, 0 failed, 0 ignored.
- Re-review fixes on `fix/audit-persistence-undo` (`6886085f`, `11628cd6`, `3ed7b730`, `2498e7a8`, `6bcda31a`, `6753e3d6`):
  history sidecar restores snapshot every existing path before mutation and
  propagate read errors, so mode-000/unreadable sidecars abort init/reset
  instead of being unlinked and lost; restored sidecars use an atomic
  owner-only 0600 temp file and restore failures are reported with the
  original error (`init.rs`, `history.rs`, `state::snapshot_file`/
  `restore_private_file`). Guards: CLI
  `init_restores_history_sidecar_owner_only`,
  `init_refuses_reset_when_history_sidecar_is_unreadable`; store
  `reset_history_rollback_keeps_sidecar_private`,
  `reset_history_reports_unreadable_sidecar`.
- F02.3 decision: `create_private_dir` stays strict for an existing
  pre-owned/permissive directory. A fresh directory is created through
  `DirBuilderExt::mode(0o700)`; a chmod `Unsupported` or `PermissionDenied`
  on that fresh directory is tolerated (mounts like FAT/exFAT/SMB reject
  chmod with EPERM and ignore POSIX modes). For an existing directory, chmod
  `PermissionDenied` is tolerated only when a probe file created inside also
  refuses chmod, proving the filesystem has no POSIX chmod; if the probe can
  chmod, the existing permissive directory is refused, preserving S09 F03.3
  for socket/lock state. Guards:
  `create_private_dir_tolerates_mount_chmod_eperm`,
  `create_private_dir_refuses_existing_permissive_dir_when_chmod_is_denied`,
  plus the Unsupported/Other chmod test.
- F02.4: `AudioSettings` fades deserialize as signed rationals so a negative
  fade reaches `Project::validate` and `sequence.audio` returns `-32602`
  without poisoning; guard
  `serve_sequence::sequence_audio_validation_error_is_invalid_params_not_poison`.
- F02.5: `docs/pitfalls/sequences.md` guard pointer now cites
  `crates/nle-store/src/state.rs` for default/config tests.
- Focused tests: nle-store state 13, document_persist 26; CLI init 3;
  serve_sequence 17; nle-core project::tests 92; wire_sequence_call 1; all
  passed. `./scripts/standards.sh`, `./scripts/doc-budget.sh`,
  `./scripts/tickets.sh check`, `git diff --check` clean.
