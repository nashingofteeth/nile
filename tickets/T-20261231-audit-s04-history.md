kind: ticket
status: active
area: tooling
branch: fix/audit-s04-history
parent:
blocked-by:

# Fix S04 history and clamp audit findings

## Context
The S04 audit found three issues around history recording/rollback and format
adoption:
- F04.1: `History::apply_shifted` detects changes/repairs using segment
  snapshots and other tracks only, so a `clamp_project` repair of the edited
  master track's `sync` flag is missed: a single-track apply can mutate `sync`
  yet return `Ok(false)`, a multi-track project can record a dead
  `Change::Track` with equal segment snapshots, and a segment-changing edit
  records `Change::Track` without the repaired flag.
- F04.2: a failed single-track `History::apply_shifted` rollback restores only
  segments and annotations, leaving the master `sync` flag repaired by
  `clamp_project`; an `Err` batch can leave the project unequal to its
  pre-edit state.
- F04.3: `apply_adopting_format` restores the pre-adoption project/history on
  a clamp-dropped paste (`keep_change` false), but drains and re-applies
  adoption clamp warnings onto the restored history, so the outcome describes
  clamp repairs for the restored project.

## Acceptance
- [ ] F04.1: edited-track metadata repairs are detected and recorded as a
      whole-track `Change::Tracks` (single and multi-track); no-op still
      returns `false`; guard
      `a_master_sync_repair_on_the_edited_track_is_recorded` in
      `crates/nle-core/src/edit/tests/history/edits.rs`.
- [ ] F04.2: failed single-track apply restores the full pre-edit track
      (segments and metadata), so an `Err` batch restores project equality;
      guard `failed_apply_restores_master_sync_on_single_track` in
      `crates/nle-core/src/edit/tests/history/edits.rs`.
- [ ] F04.3: restoring after a clamp-dropped or refused adoption edit drops
      the adoption clamp warnings while keeping legitimate warnings; guard
      `a_dropped_paste_on_a_rate_less_sequence_drops_adoption_clamp_warnings`
      in `crates/nle-core/src/action/tests/run/clip.rs`.
- [ ] Focused core tests, full `nle-core` lib, fmt, clippy, budgets,
      standards, tickets check and `git diff --check` pass; quick gate left to
      the primary on merged `main`.

## Plan
- Snapshot the full edited track before a single-track apply (segments plus
  `kind`/`muted`/`sync`). Compare the live track's full state after clamping
  and treat any non-segment metadata repair as a whole-list `Change::Tracks`,
  sharing the branch with neighbour repairs; keep the existing cheap
  `Change::Track` path when only segments change and restore the full saved
  track on rollback.
- In `apply_adopting_format`, keep adoption clamp warnings out of `History`
  until the edit survives (`keep_change`). On restore, discard only the
  adoption warnings and re-apply the pre-adoption history, preserving prior
  and attempted-edit warnings.
- Rust concept: represent track state with one value (`Track`), not parallel
  segment/metadata snapshots, and restore exactly the value captured at the
  boundary so rollback is an equality proof.

## Outcome
