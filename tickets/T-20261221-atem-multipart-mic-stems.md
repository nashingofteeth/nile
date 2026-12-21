kind: ticket
status: active
area: atem
branch: feat/atem-auto-mic-audio
parent:
blocked-by:

# import-atem concatenates multi-part MIC 1 stems

## Context

The MIC 1 auto-pick imports one stem. Long ATEM recordings are split into
numbered parts (`<show> MIC 1 01.wav`, `<show> MIC 1 02.wav`, …), matching
the video parts that already concatenate onto one show timeline. Import every
part in part order, back to back from 0, trimming the last clip to the
timeline end; copies such as `MIC 1 (copy).wav` are not parts and are ignored.

## Acceptance

- [ ] `MIC 1 01.wav` + `MIC 1 02.wav` become two clips on A1, part 01 first at
      0, part 02 right after, each with source in 0; the last clip is trimmed
      to the timeline end and parts past the end are not pooled.
- [ ] A single `MIC 1.wav` or `MIC 1 01.wav` still imports as one clip.
- [ ] `MIC 1 (copy).wav` and `MIC 10 …` are not treated as parts.
- [ ] A lone `MIC 1 02.wav` is still picked (part order, not requiring 01).
- [ ] A sequence shorter than the timeline warns with the last stem's name.
- [ ] Focused ATEM audio tests, docs (`docs/cli.md`, `docs/pitfalls/atem.md`)
      and the full gate pass.

## Plan

- Replace the single-match rank with `mic_1_part`: tokens must end in
  `MIC 1` (part 1) or `MIC 1 <digits>` (that part); sort by `(part, path)`,
  dedupe part numbers keeping the first, return `Vec<PathBuf>`.
- `add_audio_track` takes `&[PathBuf]`, adds one audio track and pushes one
  clip per stem while `at < timeline_end`, then warns if `at < timeline_end`.
- Rust concept: parse, don't rank — a filename is a part only when its token
  shape says so, so copies never enter the candidate list.

## Outcome
