kind: ticket
status: done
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
- [x] F04.1: edited-track metadata repairs are detected and recorded as a
      whole-track `Change::Tracks` (single and multi-track); no-op still
      returns `false`; guard
      `a_master_sync_repair_on_the_edited_track_is_recorded` in
      `crates/nle-core/src/edit/tests/history/edits.rs`.
- [x] F04.2: failed single-track apply restores the full pre-edit track
      (segments and metadata), so an `Err` batch restores project equality;
      guard `failed_apply_restores_master_sync_on_single_track` in
      `crates/nle-core/src/edit/tests/history/edits.rs`.
- [x] F04.3: restoring after a clamp-dropped or refused adoption edit drops
      the adoption clamp warnings while keeping legitimate warnings; guard
      `a_dropped_paste_on_a_rate_less_sequence_drops_adoption_clamp_warnings`
      in `crates/nle-core/src/action/tests/run/clip.rs`.
- [x] Focused core tests, full `nle-core` lib, fmt, clippy, budgets,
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
- Branch `fix/audit-s04-history`, commits `a881b1d0..e73dcc59` plus this
  ticket-close commit: `a881b1d0` (claim), `a6fb5343` (F04.1/F04.2),
  `e73dcc59` (F04.3).
- F04.1: `History::apply_shifted` now snapshots the full edited `Track` before
  the edit, compares `kind`/`muted`/`sync` after clamping in addition to
  segments/other tracks, and records `Change::Tracks` for either a metadata or
  neighbour repair. A single-track segment edit, a same-segment repair and a
  multi-track edited-track repair all record the repaired flag, while a true
  no-op still returns `false` with no history entry. Guard
  `a_master_sync_repair_on_the_edited_track_is_recorded` covers all four
  cases; S02 clamp-consistent snapshot behavior is unchanged.
- F04.2: both the `apply_batch` error path and the post-clamp validation error
  path restore the full saved track (segments and metadata) on a single-track
  apply; multi-track already restored the full track list. Guard
  `failed_apply_restores_master_sync_on_single_track` proves an `Err` batch
  restores project equality including the master sync flag.
- F04.3: `apply_adopting_format` holds adoption clamp/annotation warnings in a
  local until `keep_change` is true, then extends history warnings; on a
  refused or clamp-dropped edit it restores the pre-adoption project/history
  and re-applies only warnings already in history plus the attempted edit's
  own warnings. The adoption-failure restore path also keeps only the
  previous history warnings. Guard
  `a_dropped_paste_on_a_rate_less_sequence_drops_adoption_clamp_warnings`
  asserts the restored clip's adoption repair note is absent and the paste's
  own drop warning remains.
- Test placement: the three Lift range tests moved from
  `action/tests/run/clip.rs` to `action/tests/run/clip_lift.rs` to keep
  `clip.rs` under the 800-code-line cap while adding the required guard there.
- Verification observed: focused guards pass (3 `master_sync` tests and 2
  dropped-paste rate-less tests); full `cargo test -p nle-core --lib` 1,141
  passed, 0 failed, 0 ignored; `cargo clippy -p nle-core -p nile --all-targets
  -- -D warnings` pass; `RUSTDOCFLAGS="-D warnings" cargo doc -p nle-core -p
  nile --no-deps` pass; `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
  `scripts/complexity-budget.sh`, `scripts/doc-budget.sh` (31 docs, 4,682
  lines), `scripts/standards.sh` (434 rules: 408 enforced, 0 enforceable, 0
  code-shape, 26 rationale), `scripts/standards-boundaries.sh`,
  `scripts/tickets.sh check` and `git diff --check` pass.
- Not done: quick gate was not run per instructions; pending primary on merged
  `main`.
