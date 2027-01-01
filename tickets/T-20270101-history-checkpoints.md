kind: ticket
status: proposed
area: sequences
branch:
parent:
blocked-by:

# History browser and named checkpoints

## Context
Undo history lives in the sidecar (`history v40`) as grouped batches with
provenance, per-sequence stacks, and clamped snapshots; `nile history` prints
diagnostics. Users can only step undo/redo blindly: there is no way to list
entries, preview what changed, restore an older state, or keep a named
checkpoint ("before the re-cut"). Sidecars are per project and disposable but
must stay validated.

## Acceptance
- [ ] `nile history log [--json]` lists entries (id/group, label/provenance,
      sequence, undo position) without mutating; `nile history show N` prints a
      compact digest of the changed clips/tracks/settings.
- [ ] Named checkpoints: `nile checkpoint add NAME`, `list`, `rm`, and
      `restore NAME` (or `:history` panel action) capture a validated project
      snapshot and restore it as an undoable edit by default (restore is one
      history entry; a `--discard-undo` variant, if offered, requires explicit
      confirmation and documents the sidecar reset). Names are validated,
      duplicate-refused, and stored with the project/sidecar, not ad hoc files.
- [ ] TUI `:history` panel browses entries/checkpoints (`j`/`k`, Enter restore
      with confirmation, Esc closes) using the panel/snapshot pattern; render
      tests cover it and no key binding shadows catalog actions.
- [ ] Restoring a checkpoint whose snapshot no longer validates against the
      current schema (version bump) is a typed refusal naming the reason; no
      partial save. History/sidecar staleness, save failure rollback and
      `Document::save` invariants remain guarded by tests.
- [ ] Guards: `crates/nle-core` history/checkpoint model tests,
      `crates/nle-store` persistence tests, `serve` history call tests,
      `behaviour_history*`; protocol/MCP surface documented if exposed.

## Plan
- Decide storage: checkpoints inside the project file (survive sidecar
  reset, bump schema) vs in the history sidecar (cheaper, disposable). Prefer
  sidecar unless checkpoints must travel with `nile.json`.
- Restore should reuse the existing snapshot/validation/clamp path rather
  than a new loader; keep undo restorable by pushing the pre-restore state.
- Rust concept to teach: validating untrusted snapshots on load and why
  restore is an apply operation with a pre-state, not a file copy.

## Outcome
