kind: ticket
status: done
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

- [x] Sequence-anchored annotations (point markers and any sequence-anchored
      note — one anchor class) follow the length-changing edit's actual span.
      Insertion of `delta` at the edit's structural growth point moves
      `time >= point` right by `delta`. Removal of `[start, end)` leaves
      `time <= start` put, shifts `time >= end` left by `end - start` (so a
      marker at `end` lands at `start`), keeps a marker at `start` at
      `start`, and drops a marker strictly inside `(start, end)` with an
      annotation-drop warning that undo restores.
- [x] Applies to every base/synced timeline length change: ripple trim `I`/`O`
      (head and tail spans), ripple delete, ripple paste, overwrite paste
      append/straddle, gap insert, speed, extend, range
      Extract/ReplaceRange, `AddText`, `PasteRange`, and clip↔clip transition
      add/retime (a linked group that ripples the base/synced timeline will
      reuse the same shift when the linked ticket lands). A no-length-change
      edit (non-ripple `i`/`o`, effect, marker retitle) and a local
      non-synced overlay edit leave marker times untouched.
- [x] Marker read paths need no special case: `:marker ls`, `next`/`prev`,
      the marker row `◆` and JSON anchors all report shifted times; markers
      beyond the old end shift by the same formula and stay non-negative.
      `AnnotationAddSequence` times remain absolute at add time.
- [x] Undo/redo restore shifted and dropped markers through the existing
      `annotations_before`/`annotations_after` snapshots (one undo for the
      edit and its markers); a protocol `action.apply` batch containing
      length changes shifts markers in action order and validates once
      (deferred-annotation batch path covered).
- [x] Unit tests in
      `crates/nle-core/src/edit/tests/history/sequence_markers.rs` cover
      head/tail trim, insertion, inside/boundary drops, transitions,
      overwrite paste, range/text, a non-ripple no-op, overflow drops,
      deferred batches and undo; `behaviour_markers` shows
      `nile trim-in --ripple` moving markers, JSON anchors and undo, and the
      TUI markers-panel test covers the shifted panel/`next` read path.
- [x] `docs/pitfalls/annotations.md` replaces the absolute-sequence-anchor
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

- Branch `feat/ripple-sequence-markers`; commits `9863cf3a..de43f077` plus
  this close commit.
- `edit::TimelineShift` (`Insert { at, delta }` / `Remove { start, end }`) is
  planned with the sync plan and carried into `History::apply_shifted`;
  `reanchor_sequence` moves/drops `Anchor::Sequence` markers while
  `reanchor_timeline` stays clip-relative. Deferred action batches shift each
  child immediately so marker drops and shifts stay undoable; non-base and
  zero-length edits pass no shift.
- All length-changing action paths carry the shift: trims/extend/delete/
  ranges/text/speed/gap/paste share `SyncPlan`, clip↔clip transition
  add/retime pass explicit spans around the old seam/blend end, and overwrite
  paste append/straddle grows at the old end.
- Review findings folded: F01.1 transition spans, F01.2 overwrite paste
  shift, F01.3 structural growth wording/raw-playhead test, F01.4 coverage
  (deferred drop, overflow, AddText, PasteRange, JSON, TUI panel), F02.1
  overwrite-straddle growth at old end, F02.2 acceptance wording. Marker
  tests split into `history/sequence_markers.rs` for the 800-line cap.
- Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh` green (clippy, rustdoc,
  budgets, tests, demo); `docs/pitfalls/annotations.md`, `sequences.md` and
  `README.md` updated.
- Deferred: `T-20261213-track-shift-plan` can absorb the remaining suffix
  fallback spans structurally; linked groups reuse this shift once their
  ticket lands. No project/history version bump (anchor shape unchanged).
