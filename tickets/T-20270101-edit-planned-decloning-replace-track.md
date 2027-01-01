kind: ticket
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Avoid full Project deep-clones in edit::planned and add EditOp::ReplaceTrack

## Context
Two structural inefficiencies add unnecessary allocation and index-bookkeeping
complexity across `crates/nle-core/src/edit/` and `crates/nle-core/src/action/run/linked/`:

1. **Repeated deep `Project::clone()`:** `edit::planned`
   (`crates/nle-core/src/edit/mod.rs:730-748`) clones the entire `Project`
   (including the media pool with embedded `RawProbe` reports, every sequence,
   and all annotations) solely to apply `batch.ops` to one `Track`, clamp that
   track, and diff `(old_track, new_track)` with `SyncPlan::between`. Linked
   edits (`crates/nle-core/src/action/run/linked.rs:136-144, 262-273`) stack
   additional `Project::clone()` calls on top — 3 to 5 full-project clones per
   single linked edit.
2. **Whole-track replacement via `N` removes + `M` inserts:** Multi-segment
   planners (`crates/nle-core/src/edit/clip/delete.rs` via
   `replace_track_batch`, and `crates/nle-core/src/action/run/linked.rs:96-117`
   via `replace_track_ops`) emit `before.len()` `EditOp::Remove` ops followed by
   `after.len()` `EditOp::Insert` ops just to swap one track's segment vector,
   even though `History::apply` snapshots the whole track into `Change::Track` /
   `Change::Tracks` anyway.

## Acceptance
- [ ] `edit::planned` computes `SyncPlan::between` and `next_clip_id` using only
      a cloned target `Track` (plus read-only media-duration lookup and `fps`),
      without cloning `Project.media`, untouched sequences, or annotations.
- [ ] `EditOp::ReplaceTrack { track, before, after }` (with clean `apply` and
      `invert`) replaces `replace_track_ops` / `replace_track_batch`'s
      `N`-remove + `M`-insert encoding in `edit/clip/` and `action/run/linked/`.
- [ ] Redundant `Project::clone()` calls in `action/run/linked.rs` are reduced
      where only track slices are needed, while keeping pre-apply validation
      pure and atomic.
- [ ] Existing `nle-core` and `nile` test suites pass with zero behavior change
      (`scripts/check.sh --quick`).

## Plan
- Add `EditOp::ReplaceTrack { track: usize, before: Vec<Segment>, after: Vec<Segment> }`
  in `crates/nle-core/src/edit/mod.rs` and handle it in `EditOp::apply`,
  `EditOp::invert`, and `batch_tracks` (`history/apply.rs`).
- Refactor `edit::planned` to apply single-track ops onto a cloned `Track`, run
  `clamp_to_media` / `clamp_sources_to_media` using a borrowed lookup over
  `project.media`, compute `SyncPlan::between`, and compute `next_clip_id` from
  the project's max id plus any newly introduced ids on that track.
- Switch `replace_track_batch` and `replace_track_ops` to emit one
  `EditOp::ReplaceTrack` per rewritten track.
- Rust concept to highlight: **borrowing read-only context instead of cloning
  owning aggregates** and **making data representations match actual consumers**
  (representing whole-track rewrites directly instead of encoding them as O(N+M)
  index-shifting deltas).

## Outcome
