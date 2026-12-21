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
feature `6a9881cf`, ticket close on top.

- `mic_1_part` accepts stems ending in `MIC 1` (part 1) or `MIC 1 <digits>`
  (that part); copies (`MIC 1 (copy).wav`) and `MIC 10 …` are not parts.
  Stems sort by `(part, path)`, duplicate part numbers keep the first path.
- `add_audio_track` takes the stem list, adds one audio track and pushes one
  clip per stem (source in 0) back to back from 0 while `at < timeline_end`;
  the last clip is trimmed to the timeline end, stems past the end are not
  pooled, and a short sequence warns with the last placed stem's name.
- Tests: `behaviour_atem_audio.rs` stays at 6 tests, now covering concat
  order and trim, ignored copy and part past the end, short multi-part
  warning, lone part 02, case/punctuation/no-part-number variants,
  `--audio`/`--no-audio`, append reuse and video-only near misses.
- Docs: `docs/cli.md` and `docs/pitfalls/atem.md` describe the part shape and
  back-to-back placement.
- Smoke: scratch copy of the Solstice log with symlinked Video ISO Files and
  test stems (2 s `01`, 5 s `02`, plus a `(copy)`) imported V1 37 / V2 18
  segments and A1 with clips 0–2 s and 0–5 s on assets 4 and 5; the copy was
  ignored and the tail warning named `show MIC 1 02.wav`.
- Residual risk: parts are laid end to end by part number, not aligned to the
  log's per-part start timecodes; if a stem runs longer than its video part,
  later stems shift late by that difference. Single-stem shows are unchanged.
- Gate: `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed on the branch:
  `tests (default): 3416 passed, 0 failed, 0 ignored`;
  `tests (headless): 862 passed, 0 failed, 0 ignored`;
  `test totals: 4278 passed, 0 failed, 0 ignored`.
