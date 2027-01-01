kind: ticket
status: proposed
area: annotations
branch:
parent:
blocked-by:

# Marker-range exports and chapter metadata

## Context
Sequence markers are annotations with timeline anchors that follow edits
(`docs/pitfalls/annotations.md`), and export renders a sequence to a file. There
is no way to deliver each marked range as its own clip or to carry markers as
MP4 chapters, so "export the good takes" is manual.

## Acceptance
- [ ] `nile export --marker-ranges -o DIR/` renders one output per consecutive
      marker-delimited span (or explicit start/end marker pairs, documented),
      naming files deterministically from marker titles with a safe-slug rule
      and collision suffix; ranges are frame-exact and honour the sequence's
      preset/canvas/audio settings.
- [ ] `nile export --chapters` (with or without `--marker-ranges`) embeds
      sequence-marker chapters into MP4 metadata (ffmetadata file passed via
      the export argv; argv guard covers quoting/escaping), with titles/start
      times validated and non-MP4 outputs refused or documented.
- [ ] Anchors resolve through the same playhead/anchor machinery as the TUI;
      markers with missing/degenerate ranges (zero length, past end) are typed
      refusals before any spawn, and a marker edited after planning fails
      cleanly.
- [ ] Outputs publish atomically (temp + rename, no overwrite of an existing
      file unless explicitly forced) and a mid-batch failure reports what
      landed; partial files are cleaned up.
- [ ] Tests: range-planner unit tests (pure), CLI behaviour tests with the
      canonical fixtures (chapter list via ffprobe, per-file durations/frame
      counts), hostile marker/name tests; docs updated in
      `docs/pitfalls/annotations.md` and `docs/pitfalls/render-report.md`.

## Plan
- Split pure planning (markers -> ordered frame ranges/names/chapters) from
  the existing export execution path; planning runs without ffmpeg.
- Reuse the export graph unchanged per span (same range/clamp rules as the
  classic path) rather than a new renderer.
- Rust concept to teach: pure plan -> apply, and making invalid ranges
  unrepresentable in the plan type.

## Outcome
