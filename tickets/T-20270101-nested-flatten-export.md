kind: ticket
status: proposed
area: mpv-ffmpeg
branch:
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 2: export graph integration

## Context
After the pure flatten resolver lands, the export graph compiler must render
nested sequences instead of refusing `CompileError::NestedSequence`.

## Acceptance
- [ ] `compile_export`/`compile_audio_only`/preview-compile paths flatten the
      target sequence through the core resolver before choosing the classic or
      multi-track graph; nested base video, overlays, text/adjustments,
      transitions at legal boundaries and audio tracks render with exact timing.
- [ ] Sequence settings compatibility follows the resolver; unsupported
      combinations still refuse typed with a clear error that names the nested
      segment/sequence, never silently black/silent.
- [ ] Export tests (single-video classic shape where possible, multi-track
      overlays/audio, nested recursion, window trim, nested-only export) compare
      nested output against equivalent flat timelines/frame checks; existing flat
      exports stay byte-identical.
- [ ] Docs/pitfalls and standards guards updated; focused/export suites and
      full gate pass; quick gate recorded.

## Plan
Adapt graph entry points to substitute the flattened timeline/settings while
keeping export specs/gain/quality behavior; route compile errors through the
resolver's typed errors.

## Outcome
