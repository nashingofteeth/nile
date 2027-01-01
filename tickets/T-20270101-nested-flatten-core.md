kind: ticket
status: proposed
area: sequences
branch:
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
- [ ] Public pure API (e.g. `flatten_sequence(project, sequence, window)` in
      `nle-core`) recursively resolves nested `Segment::Sequence` references
      for a full sequence or an exact `[start, end)` window, using checked
      arithmetic and typed `FlattenError` for missing/self/cyclic targets,
      invalid windows and windows cutting transitions.
- [ ] Output is a flat `Timeline` with fresh unique segment ids plus an origin
      map `(flat id -> root/child sequence id, original segment id)`; no
      `Segment::Sequence` remains; leaf clips/text/adjustments/transitions keep
      their exact time/source semantics after window slicing.
- [ ] Track layout is deterministic: parent tracks keep their order; a child
      base track of the matching kind inlines at the nested slot; extra child
      video/audio tracks are emitted time-aligned with gaps outside the window;
      muted/inherited mute semantics are explicit; parent audio-track nesting
      has defined behavior.
- [ ] Settings mismatch (fps/canvas/fit/audio post/audio source/export preset)
      is refused typed rather than silently ignored; docs/pitfalls/sequences.md
      and a standards rule/guard describe the resolver.
- [ ] Focused/core tests cover recursion, windows, trim boundaries, overlays,
      audio tracks, ids/origins, muted tracks, cycles/settings/transition-cut
      refusals; clippy/fmt/doc/line/complexity/doc-budget/standards/tickets/diff
      pass; quick gate recorded.

## Plan
Add `nle-core/src/flatten.rs` (or a project submodule), reuse
`Timeline::slice_range` for exact child windows, recursively expand tracks with
fresh ids/origins, and refuse incompatible child sequence settings and cut
transitions explicitly. Existing renderers stay refusing until slice 2.

## Outcome
