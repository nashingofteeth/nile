kind: ticket
status: done
area: sequences
branch: feat/nested-flatten-core
parent:
blocked-by:

# Nested rendering slice 1: pure recursive flatten resolver

## Context
Nested sequences are representable, validated, editable and persisted, but
render/export/preview/proxy currently refuse `Segment::Sequence` with typed
errors. Rendering needs a project-aware resolver that expands nested windows
into ordinary flat segments before compilation. Keep this slice pure in
`nle-core` (no ffmpeg/preview changes yet) so the flatten semantics, id
remapping and settings compatibility are testable on their own.

## Acceptance
- [x] Public pure API (e.g. `flatten_sequence(project, sequence, window)` in
      `nle-core`) recursively resolves nested `Segment::Sequence` references
      for a full sequence or an exact `[start, end)` window, using checked
      arithmetic and typed `FlattenError` for missing/self/cyclic targets,
      invalid windows and windows cutting transitions.
- [x] Output is a flat `Timeline` with fresh unique segment ids plus an origin
      map `(flat id -> root/child sequence id, original segment id)`; no
      `Segment::Sequence` remains; leaf clips/text/adjustments/transitions keep
      their exact time/source semantics after window slicing.
- [x] Track layout is deterministic: parent tracks keep their order; a child
      base track of the matching kind inlines at the nested slot; extra child
      video/audio tracks are emitted time-aligned with gaps outside the window;
      muted/inherited mute semantics are explicit; parent audio-track nesting
      has defined behavior.
- [x] Settings mismatch (fps/canvas/fit/audio post/audio source/export preset)
      is refused typed rather than silently ignored; docs/pitfalls/sequences.md
      and a standards rule/guard describe the resolver.
- [x] Focused/core tests cover recursion, windows, trim boundaries, overlays,
      audio tracks, ids/origins, muted tracks, cycles/settings/transition-cut
      refusals; clippy/fmt/doc/line/complexity/doc-budget/standards/tickets/diff
      pass; quick gate 5,251 passed, 0 failed, 0 ignored.

## Plan
Add `nle-core/src/flatten.rs` (or a project submodule), reuse
`Timeline::slice_range` for exact child windows, recursively expand tracks with
fresh ids/origins, and refuse incompatible child sequence settings and cut
transitions explicitly. Existing renderers stay refusing until slice 2.

## Outcome
Implemented `crates/nle-core/src/flatten.rs` (`flatten_sequence`, `FlattenedTimeline`,
`SegmentOrigin`, typed `FlattenError`) exported from the crate root and covered
by `crates/nle-core/src/flatten/tests.rs` and `flatten/tests/review.rs` (15 tests: full/trimmed windows, base
inline, overlay/audio alignment, muted parent/child, audio-track nesting,
recursive/repeated siblings, transitions cut/owner remap, missing/self/cycle,
invalid windows, overflow windows, settings mismatches, leaf
speed/text/adjustment slicing, transition-adjacency invariants and empty-extra
omission). Docs and `PITFALLS.sequences.046` describe the resolver;
render/export/preview/proxy remain typed refusals pending slice 2.

Review follow-ups: flatten refuses unsafe transition neighbour adjacency typed
(`FlattenError::TransitionAdjacency`) instead of emitting an
invariant-violating timeline; all-gap extra child tracks are omitted; nested
window bounds/overflow are validated first (including muted tracks) and
reported as `InvalidWindow` naming sequence/segment; the ticket has one clear
Outcome section. Guards cover all three cases.

Second re-review: transition-adjacency refusals also cover boundary-aligned
windows that keep a transition without its matching clip neighbours, with the
typed policy guarded by `aligned_window_including_transition_keeps_typed_or_valid_policy`;
flattened transition details use a single colon; the stale Outcome quick-gate
sentence was removed.
