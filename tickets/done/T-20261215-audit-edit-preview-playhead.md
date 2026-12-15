kind: ticket
status: done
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

- [x] `extend_gap_tail_on`/`extend_gap_head_on` never leave adjacent Gap
      segments when growing into/over another gap (tail/head tests).
- [x] Adjacent gaps trim as one region and consume the whole region; clip
      trims growing a gap coalesce adjacent gaps (region test).
- [x] Negative `--at` on an empty track refuses gap and paste with `NoSegment`.
- [x] `DeleteRange` extract beside a blend syncs other tracks by the net
      range span; left/right handle-restore tests pass.
- [x] Delete-a-side matrix rows are covered: gap-left dd/ripple, clip-right
      fade dd, range lift both sides, range extract with overlay.
- [x] `trim_blend_on` doc comment matches black-side behavior.
- [x] `clamp_to_media` keeps transition side rate when snapping duration
      (test steady rate).
- [x] `render_order` puts the unit containing an exact boundary focus first.
- [x] A new Ready EDL replaces old `preview_ready` ranges rather than merging.
- [x] Ctrl-b/f/t and intercepted crop-key/marker keys cancel pending
      sequences; crop-key hint modes join the render-hint matrix.
- [x] `PasteRange` reports no playhead when clamp drops it; playhead doc
      matches armed-at-commit undo; serve Extend and batch clamp have tests;
      marker miss asserts file untouched.
- [x] Non-UTF-8 export/trim output paths refuse before rendering.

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

Commits `b2aa0fc3`, merge `549373c2`, `c19e15a4`, review fix `b3ff6f2d`
(plus this ticket close) on `fix/audit-edit-preview-playhead`; full gate
passed on `b3ff6f2d` with `CHECK_SKIP_INSTALL=1 scripts/check.sh` (exit 0,
3,778 passed: 3,040 default + 738 headless). The merge resolution put the
non-UTF-8 output guard on `still_frame_quiet`, covering both `still_quiet`
and `still_export_quiet`.

Review fixes: unknown-media transition sides stay untouched instead of
dropping the blend; `DeleteRange` computes the real removed span including
an unrestored head-fade blend and synced tracks use both endpoints; negative
`--at` on an empty track now refuses `PasteRange` too; the head-coalesce test
uses an interior 1.0 s target instead of a duplicate boundary snap.
Residual: no-op/scratch preview `last_preview` lookups when a Ready arrives
outside the playhead range remain governed by the new per-build pending list.
