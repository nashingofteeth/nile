kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Timeline clip thumbnails

## Context
The pool caches RGB thumbnails under `.nile/project-<file>/cache/thumbs/`, and
the timeline draws a cached peak waveform row beneath each audio-bearing
track (`panel_heights_with_info`). Video clips have no thumbnail strip, so
scanning a long timeline is text-only. Thumbnails are derived cache data, never
project state.

## Acceptance
- [ ] A toggle (`:thumbs` or a Normal-mode key listed in README) shows a
      cached still strip inside video clip rows at the current zoom; off by
      default or documented default, layout and `panel_heights_with_info`
      account for it without breaking existing render tests.
- [ ] Stills are sampled at deterministic source positions (keyed by asset
      signature/clip source range/width bucket), cached under a disposable
      cache dir with atomic writes and stale-entry invalidation like frames;
      no spawn happens on the UI thread (worker + refresh event) and failures
      degrade to a placeholder without error spam.
- [ ] Render tests with `ratatui::backend::TestBackend` cover on/off, narrow
      clips, zoom levels, missing cache, and a failed worker; cache tests cover
      key stability and source-removal invalidation.
- [ ] `docs/pitfalls/mpv-ffmpeg.md` (cached media notes) or the analysis doc
      records the cache contract and guards; `scripts/check.sh` green.

## Plan
- Reuse the pool thumbnail generator rather than adding a second ffmpeg path;
  if the pool path cannot express source offsets, extend it in `nle-ffmpeg`
  with argv tests.
- Keep derive/apply split: a pure strip-layout planner computed from viewport,
  clip spans and track heights, then a renderer fed by cache lookups.
- Rust concept to teach: separating derived view state from project state and
  making cache keys explicit (`AssetSignature` + range).

## Outcome
