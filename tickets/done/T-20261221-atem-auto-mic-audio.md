kind: ticket
status: done
area: atem
branch: feat/atem-auto-mic-audio
parent:
blocked-by:

# import-atem auto-picks the MIC 1 stem

## Context

Every ATEM ISO show directory on the video volume carries `Audio Source
Files/<show> MIC 1 01.wav` (plus MIC 2 and CAM 1–8 stems), but
`nile import-atem` only adds an audio track when `--audio FILE` is passed, so
a plain `nile import-atem show.drp` imports video only. The switcher log has
no audio entries and the importer ignores the ISO files' embedded audio. The
MIC 1 stem is the programme mic: make it the default when it sits beside the
log; no stem means a video-only import.

## Acceptance

- [x] `nile import-atem show.drp` with `Audio Source Files/<show> MIC 1 01.wav`
      beside the log adds one `Audio` track with a clip from 0 to the shorter
      of the file and the timeline end, asset pointing at that WAV.
- [x] A missing `Audio Source Files/` directory or missing MIC 1 stem imports
      video only, no error and no audio track.
- [x] `MIC 10` does not match; hidden (`._*`) files are ignored.
- [x] `--audio FILE` still overrides the auto pick; `--no-audio` forces a
      video-only import and conflicts with `--audio`.
- [x] `--append` keeps its existing audio-track reuse with the auto pick.
- [x] Focused ATEM behaviour tests, parity help goldens, docs (`docs/cli.md`,
      `docs/pitfalls/atem.md`) and the full gate pass.

## Plan

- Resolve the audio path before `add_audio_track`: explicit `--audio` wins,
  `--no-audio` disables the default, otherwise scan
  `<show dir>/Audio Source Files/*.wav` for `MIC` followed by `1` as whole
  tokens; the canonical `MIC 1` / `MIC 1 01` ending wins over copies and later
  parts, then filename order.
- Keep `add_audio_track` as the single placer (one clip 0..min(end, length));
  its short-file warning names the file instead of `--audio`.
- Rust concept: `Option<PathBuf>` as the "maybe audio" decision (no sentinel
  path), and `Iterator` adapters (`filter_map`/`filter`/`collect`) replacing a
  manual directory loop.
- Tests in `crates/nle-cli/tests/behaviour_atem_audio.rs`; recapture CLI help
  parity.

## Outcome

Landed on `feat/atem-auto-mic-audio` from `0c36bbff`: claim `007d9398`, feature
`9c1f3968`, docs `e2028a9e`, review fix `aaeae3a4`, ticket close on top.

- `import-atem` now resolves programme audio as `--audio FILE` → the show's
  MIC 1 stem → none (video only). Discovery reads `<log dir>/Audio Source
  Files/`, skips hidden files, requires a `.wav` extension (case-insensitive)
  and `MIC` then `1` as whole tokens, prefers stems ending in `MIC 1` or
  `MIC 1 01` over copies/later parts, then sorts by path. `--no-audio` skips
  the default and conflicts with `--audio`; `no-audio` joined `BOOL_FLAGS`
  for the clap strict-bool guard.
- `add_audio_track` is unchanged in placement (one clip 0..min(end, length));
  its short-file warning names the file.
- Tests: new `behaviour_atem_audio.rs` (6 tests: auto pick and warning text,
  near-miss names, canonical winner + fallback, `.WAV`/punctuation variants,
  `--audio` override + `--no-audio` + clap exit 2 conflict, append track
  reuse); existing `behaviour_atem.rs` 23 tests still pass; CLI help parity
  goldens recaptured.
- Docs: `docs/cli.md` and `docs/pitfalls/atem.md` describe the token rule,
  canonical preference, overrides and guard battery.
- Real-show smoke (scratch project, show dir untouched): the Solstice log
  imports V1 37 segments, V2 18 segments and A1 one clip pointing at
  `261214_Solstice_Arrangement MIC 1 01.wav` (asset 4).
- Residual risk: the probed WAV duration prints 6 decimals (1094.083333 vs
  timeline 1094.0833333), so the stem is one frame shorter after the frame
  clamp and the import reports the tail-silent and clamp warnings; pre-existing
  `--audio` behaviour for long files. Multi-part MIC stems (`MIC 1 02`…) are
  not concatenated; only one stem is picked. Review deferred that to a later
  slice.
- Gate: `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed on the branch:
  `tests (default): 3416 passed, 0 failed, 0 ignored`;
  `tests (headless): 862 passed, 0 failed, 0 ignored`;
  `test totals: 4278 passed, 0 failed, 0 ignored`.
- Review findings fixed before close: F01.1 ticket closure (this commit),
  F02.1 docs glob wording, F03.1 canonical preference + variant tests,
  F04.1 conflict test asserts clap exit 2 and `--no-audio` in the message.
