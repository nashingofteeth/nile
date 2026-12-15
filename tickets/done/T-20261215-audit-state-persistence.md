kind: ticket
status: done
area: sequences
branch: fix/audit-state-persistence
parent:
blocked-by:

# Audit hardening: state, session hand-off and history invariants

## Context

The 2026-12-15 audit at `93ed0e8e` found persistence/hand-off gaps: raw CLI
writes lacked `WriteGuard`, register sidecars bypassed private state-dir
creation, `Session::save_if` rewrote the register on every save, legacy
register migration ran during refused loads, read-only history lookup missed
symlinked legacy sidecars, v27 migration reset history before validating the
body, `Document::save` panicked on an empty sequence list, and history/track
substitution and `edit_tracks` had scope/clamp gaps. These are addressed
together as one state-invariant slice.

## Acceptance

- [x] `nile import`, append EDL/OTIO/ATEM imports and `nile seek` capture
      `WriteGuard` before loading and check before saving.
- [x] Register migration/save create a private state dir and keep the
      migrated file private; `Session` reads legacy registers without
      migrating until a register write.
- [x] `Session::save_if` writes the register only when its in-memory value
      changed, so project/history-only saves do not restamp or steal register
      ownership.
- [x] `nile history` reads the legacy adjacent sidecar through
      `state::legacy_history_path` (symlink aliases share it).
- [x] `project migrate` validates the current-version body before resetting
      its history sidecar.
- [x] `Document::save`/`rebuild` and `clamp_project_all` refuse an empty or
      missing-active project with a typed error instead of panicking.
- [x] `History::edit_tracks` clamps clips to media before recording;
      undo/redo refuses a change recorded for another sequence.
- [x] `Document::save_history` takes the project path and writes only its
      sidecar, documented like `reset_history`.

## Plan

- Put the register's persisted snapshot beside `register_stamp` in `Session`
  so `save_if` can distinguish a yanked in-memory value from an unchanged
  one without rewriting or adopting the file.
- Reuse `WriteGuard` and `create_private_dir`; no new guard type.
- Validate before clamp in migration; make `clamp_project_all` bail out
  early for an invalid sequence list so `Document::save` reaches `validate`.
- Teach: state snapshots (`Option<Register>`) make "the register changed in
  memory" explicit, while checks at the shared boundary prevent two writers
  from silently overwriting each other.

## Outcome

Commits `ed1a6a3b` and `12da04c0` (plus this ticket close) on
`fix/audit-state-persistence`; full gate passed on `12da04c0` with
`CHECK_SKIP_INSTALL=1 scripts/check.sh` (exit 0).

Review follow-ups folded into the slice: a legacy history migration now
rebaselines the write guard (import/add/sequence/group), an explicit same-value
CLI/TUI yank still restamps the register via a separate touched bit, and the
legacy clipboard migration wording is documented as first-write. The TUI's
non-register actions no longer rewrite the register either. Residual risk:
concurrent-writer races during the initial loads remain conservative stale
refusals, and a failed final intent-store save is handled in the protocol slice.
