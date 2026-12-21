kind: ticket
status: done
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

- [x] `MIC 1 01.wav` + `MIC 1 02.wav` become two clips on A1, part 01 first at
      0, part 02 right after, each with source in 0; the last clip is trimmed
      to the timeline end and parts past the end are not pooled.
- [x] A single `MIC 1.wav` or `MIC 1 01.wav` still imports as one clip.
- [x] `MIC 1 (copy).wav` and `MIC 10 …` are not treated as parts.
- [x] A lone `MIC 1 02.wav` is still picked (part order, not requiring 01).
- [x] A sequence shorter than the timeline warns with the last stem's name.
- [x] Focused ATEM audio tests, docs (`docs/cli.md`, `docs/pitfalls/atem.md`)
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

Landed on `feat/atem-auto-mic-audio` on top of `d6880c3a`: claim `105f5fd2`,
feature `6a9881cf`, close `78492821`, review fix `1313859e`, delta nits
`9cb6bad7`.

- `mic_1_part` accepts stems ending in `MIC 1` (part 1) or `MIC 1 <digits>`
  (that part); parentheses stay attached when tokenizing, so `MIC 10 …`,
  `MIC 1 (copy).wav` and `MIC 1 (1).wav` are not parts. Stems sort by
  `(part, path)`, duplicate part numbers keep the first path.
- `add_audio_track` takes the stem list and the timeline fps, adds one audio
  track and pushes one clip per stem (source in 0) back to back from 0 while
  `at < timeline_end`. Each length is snapped to whole timeline frames with
  `whole_frames` (now public in `nle_core::time`, shared with the clamp)
  before `at` advances, stepping one frame down when rounding up would pass
  the media or the time left; the last clip is trimmed to the time left,
  stems past the end are not pooled, and a short sequence warns with the last
  placed stem's name.
- Tests: `behaviour_atem_audio.rs` has 10 tests: concat order and trim,
  ignored copy and part past the end, short multi-part warning, lone part 02,
  case/punctuation/no-part-number variants, `(1)` copy suffix, duplicate part
  keeps first path, part longer than the remaining timeline, frame snapping
  with no clamp note, `--audio`/`--no-audio`, multi-part append order and
  reuse, video-only near misses.
- Docs/help: `docs/cli.md` and `docs/pitfalls/atem.md` describe the part shape
  and back-to-back placement; `--audio`/`--no-audio` help names the parts and
  parity goldens are recaptured.
- Smoke: scratch copy of the Solstice log with symlinked Video ISO Files and
  test stems (`(1)` 2 s, `01` blue.mp4 5.005 s, `02` red.mp4 5 s) imported V1
  37 / V2 18 segments and A1 clips 0–5 s on `01` and 0–5 s on `02`; the copy
  was ignored, no clamp note was printed, and the tail warning named `02`.
- Residual risk: parts are laid end to end by part number, not aligned to the
  log's per-part start timecodes; if a stem runs longer than its video part,
  later stems shift late by that difference. Single-stem shows are unchanged.
- Review findings fixed before close: F01.1 `(1)` copy parsed as a part,
  F02.1 frame-snapped boundaries and warning consistency, F03.1 guard gaps
  (numeric copy, duplicate part, longer-than-remaining trim, frame snap,
  multi-part append), F04.1 `--size` doc wording and help text.
- Delta review nits fixed in `9cb6bad7`: `whole_frames` doc merged into one
  comment; duration read from the probe report and snapped before `add_asset`
  so a sub-frame stem is never pooled; docs say the audio track is reused
  with `--append`.
- Gate: `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed after `9cb6bad7`:
  `tests (default): 3420 passed, 0 failed, 0 ignored`;
  `tests (headless): 866 passed, 0 failed, 0 ignored`;
  `test totals: 4286 passed, 0 failed, 0 ignored`.
