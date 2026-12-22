kind: ticket
status: done
area: tooling
branch: fix/audit-state-persistence
parent:
blocked-by:

# Audit fixes: state/session persistence integrity

## Context

Audit pin `d74939b9` findings remaining after the persistence/format-adoption slice:

- S02 F01.3: `nile project migrate` backs up/rewrites the project before `reset_history`; a history backup/reset failure exits 1 with the project already migrated, and a refused save can leave a backup created before validation.
- S02 F01.5: legacy adjacent history copy-in happens during load before commands can refuse (`sequence rm/regenerate`, `project add`, `import`), so a refused command mutates `.nile/project-<file>/history.json`.
- S02 F01.6: TUI `:add` saves the project before checking history currency; `persist_and_refresh` saves history after `persist_playhead` without re-checking project stamp, allowing a half-transaction on a stale history sidecar.
- S02 F01.7: `Session::set_audio` mutates the document/history/revision before `save_if`; a save failure leaves the audiosetting changed in memory and a later save persists it.
- S09 F09.1: a mutation after the project file is removed silently recreates `nile.json` instead of refusing (`changed_on_disk`/`ensure_current` treat missing file as unchanged).
- S09 F09.2: socket-mode `analysis.*`/`transcribe` bypass `refresh_foreign`, unlike `--stdio` and the documented serve rule.

## Acceptance

- [x] `project migrate` validates before any backup/write and either leaves project+history untouched on failure or completes both (or documents an atomic strategy test).
- [x] A refused legacy-load command creates no `.nile/` history sidecar and does not migrate; `load_without_migration` stays read-only.
- [x] TUI `:add` / `persist_and_refresh` check both project and history stamps before writing either, with a stale-history test.
- [x] Failed `set_audio` save restores the in-memory document and history stack/state (regression test).
- [x] A mutation after the project file disappears refuses instead of recreating it; socket mode refreshes foreign writes before `analysis.*`/`transcribe`.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Reorder migration validation and backups so no backup/write happens for a refused body, and treat history reset failure consistently with project write; decide transactional ordering.
- Separate load-without-migration from load-for-write where refusal can occur; keep refused commands read-only.
- Route TUI persistence through one both-stamps precheck before project/history writes.
- Clone-adopt or rollback `Session::set_audio` on save error.
- Make missing project a stale/foreign refusal in `ensure_current`; call the same refresh before analysis/transcribe dispatch in socket mode.
- Teach: a multi-file write boundary must check all preconditions and order side effects so failure leaves either the old state intact or a complete new state.

## Outcome

Completed on `fix/audit-state-persistence`, commits `5fa920cf..40a7daa2`:
transactional migration with rollback backups, no load-time legacy history copy-in,
paired project/history saves with baseline restore on every failure (including
TUI UI/cursor checks and actor preservation), missing-project refusal, socket
analysis/transcribe foreign refresh, and the playhead note update. Full gate at
`40a7daa2`: 4449 tests passed (3558 default + 891 headless), 0 failed/ignored.
Review clean after iterative failure-path fixes; local `shellcheck` unavailable
(CI runs it).
