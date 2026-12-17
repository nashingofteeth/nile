kind: ticket
status: active
area: annotations
branch: feat/ripple-sequence-markers
parent:
blocked-by:

# Point markers ripple with the timeline span

## Context

Sequence-level point markers (`Anchor::Sequence { time }`, created by
`:marker`, marker mode's `a` and `Action::AnnotationAddSequence`) are
currently absolute timeline points: `reanchor_timeline` passes them through
untouched and `docs/pitfalls/annotations.md` says an edit leaves them at
their time. After a ripple trim, delete, paste, gap insert or speed change the
content moves but these markers stay put, so chapters and bare markers drift
off the footage they name. Clip-relative point/range markers
(`Anchor::Timeline`) already follow via `reanchor_timeline`; source anchors
stay media times.

The same explicit removed/inserted span that fixes synced-track trims
(`T-20261217-trim-sync-span`) must drive marker times, or a head trim would
shift markers at the suffix boundary instead of the trimmed head.

## Acceptance

- [ ] Sequence-anchored annotations (point markers and any sequence-anchored
      note — one anchor class) follow the length-changing edit's actual span.
      Insertion of `delta` at `at` moves `time >= at` right by `delta`.
      Removal of `[start, end)` leaves `time <= start` put, shifts
      `time >= end` left by `end - start` (so a marker at `end` lands at
      `start`), keeps a marker at `start` at `start`, and drops a marker
      strictly inside `(start, end)` with an annotation-drop warning that
      undo restores.
- [ ] Applies to every base/synced timeline length change: ripple trim `I`/`O`
      (head and tail spans), ripple delete, ripple paste, gap insert, speed,
      extend, range Extract/ReplaceRange, and a linked A/V or multi-cam group
      when it ripples the base/synced timeline. A no-length-change edit
      (non-ripple `i`/`o`, effect, marker retitle) and a local non-synced
      overlay edit leave marker times untouched.
- [ ] Marker read paths need no special case: `:marker ls`, `next`/`prev`,
      the marker row `◆` and JSON anchors all report shifted times; markers
      beyond the old end shift by the same formula and stay non-negative.
      `AnnotationAddSequence` times remain absolute at add time.
- [ ] Undo/redo restore shifted and dropped markers through the existing
      `annotations_before`/`annotations_after` snapshots (one undo for the
      edit and its markers); a protocol `action.apply` batch containing
      length changes shifts markers in action order and validates once
      (deferred-annotation batch path covered).
- [ ] Unit tests in `crates/nle-core/src/edit/tests/history/annotations.rs`
      cover head/tail trim, insertion, inside/boundary drops, a non-ripple
      no-op and undo; a CLI/behaviour test (`behaviour_markers` or the
      existing marker battery) shows `nile trim-in --ripple` moving
      `:marker ls` times and undo restoring them.
- [ ] `docs/pitfalls/annotations.md` replaces the absolute-sequence-anchor
      rule with the ripple-span rule; `docs/pitfalls/sequences.md` notes the
      sync/timeline plan moves markers too; full gate green.

## Plan

- Carry one typed timeline shift from edit planning into `History::apply`
  instead of reconstructing it from `before`/`after` track suffixes:

  ```rust
  enum TimelineShift {
      Insert { at: Seconds, delta: Seconds },
      Remove { start: Seconds, end: Seconds },
  }
  ```

  The two variants make "grew and shrank" / "delta disagrees with span"
  unrepresentable, and marker rules match exhaustively. Sync followers and
  sequence markers consume the same value; a linked group ripple supplies it
  once. Reuse `RemovedSpan` from `T-20261217-trim-sync-span` (or the
  structural `SyncPlan` of `T-20261213-track-shift-plan` if that lands first)
  so a head trim reports its head span, not the suffix boundary.
- Add a sibling to `reanchor_timeline` (e.g. `reanchor_sequence`) called from
  `apply`/`apply_multi_track` with the recorded `annotations_before` snapshot;
  record drops through `self.warnings` like timeline-anchor drops so the
  existing undo change restores shifts and drops together. For
  `defer_annotations` batches, accumulate shifts in action order and apply
  before the final validation, keeping marker drops undoable and validation
  behavior unchanged.
- Keep `Anchor::Timeline` and source reanchoring untouched; only
  `Anchor::Sequence` times change. Times remain non-negative rationals on the
  project grid; no project/history version bump since the anchor shape is
  unchanged.
- Teach: a timeline shift is an edit-plan value shared by sync and
  annotations rather than inferred twice; the boundary rules express "markers
  name content, not a coordinate" while keeping a point on the cut seam
  alive; tests pin the head-trim case where suffix inference would shift the
  wrong markers.

## Outcome
