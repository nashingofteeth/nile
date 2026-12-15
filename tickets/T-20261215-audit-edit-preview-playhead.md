kind: ticket
status: active
area: transitions
branch: fix/audit-edit-preview-playhead
parent:
blocked-by:

# Audit hardening: edit semantics, preview order, TUI keys and playhead

## Context

The 2026-12-15 audit found remaining edit/preview/playhead issues: gap
extension left adjacent Gap segments, adjacent gap trims did not treat a gap
region as one, negative positions on empty tracks appended silently, range
extract built the wrong synced removal span beside a blend, transition clamp
changed side rates, focus-boundary window order was reversed, old preview-ready
ranges survived a new EDL, Ctrl/intercepted keys leaked pending sequences,
crop-key hints were unguarded, no-op range paste moved the playhead, and
non-UTF-8 export/trim outputs went through lossy ffmpeg argv.

## Acceptance

- [ ] `extend_gap_tail_on`/`extend_gap_head_on` never leave adjacent Gap
      segments when growing into/over another gap (tail/head tests).
- [ ] Adjacent gaps trim as one region and consume the whole region; clip
      trims growing a gap coalesce adjacent gaps (region test).
- [ ] Negative `--at` on an empty track refuses gap and paste with `NoSegment`.
- [ ] `DeleteRange` extract beside a blend syncs other tracks by the net
      range span; left/right handle-restore tests pass.
- [ ] Delete-a-side matrix rows are covered: gap-left dd/ripple, clip-right
      fade dd, range lift both sides, range extract with overlay.
- [ ] `trim_blend_on` doc comment matches black-side behavior.
- [ ] `clamp_to_media` keeps transition side rate when snapping duration
      (test steady rate).
- [ ] `render_order` puts the unit containing an exact boundary focus first.
- [ ] A new Ready EDL replaces old `preview_ready` ranges rather than merging.
- [ ] Ctrl-b/f/t and intercepted crop-key/marker keys cancel pending
      sequences; crop-key hint modes join the render-hint matrix.
- [ ] `PasteRange` reports no playhead when clamp drops it; playhead doc
      matches armed-at-commit undo; serve Extend and batch clamp have tests;
      marker miss asserts file untouched.
- [ ] Non-UTF-8 export/trim output paths refuse before rendering.

## Plan

- Coalesce gaps through one batch helper (simulate the ops, fold adjacent
  gaps, swap a `replace_track_batch` only when needed) so every extend/trim
  producer keeps the model invariant without duplicating index math.
- Route gap consume through a region helper and use the explicit net span for
  DeleteRange sync.
- Keep preview-ready ranges per build and swap them when the new EDL loads;
  clear pending in intercepted key branches; test the boundary and key cases.
- Teach: invariants belong at the batch boundary (simulate + fold) and
  per-build state keeps old EDL readiness separate from the new build.

## Outcome
