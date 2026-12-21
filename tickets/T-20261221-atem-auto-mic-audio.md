kind: ticket
status: active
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

- [ ] `nile import-atem show.drp` with `Audio Source Files/<show> MIC 1 01.wav`
      beside the log adds one `Audio` track with a clip from 0 to the shorter
      of the file and the timeline end, asset pointing at that WAV.
- [ ] A missing `Audio Source Files/` directory or missing MIC 1 stem imports
      video only, no error and no audio track.
- [ ] `MIC 10` does not match; hidden (`._*`) files are ignored.
- [ ] `--audio FILE` still overrides the auto pick; `--no-audio` forces a
      video-only import and conflicts with `--audio`.
- [ ] `--append` keeps its existing audio-track reuse with the auto pick.
- [ ] Focused ATEM behaviour tests, parity help goldens, docs (`docs/cli.md`,
      `docs/pitfalls/atem.md`) and the full gate pass.

## Plan

- Resolve the audio path before `add_audio_track`: explicit `--audio` wins,
  `--no-audio` disables the default, otherwise scan
  `<show dir>/Audio Source Files/*.wav` for `MIC` followed by `1` as whole
  tokens and take the first sorted match.
- Keep `add_audio_track` as the single placer (one clip 0..min(end, length));
  its short-file warning names the file instead of `--audio`.
- Rust concept: `Option<PathBuf>` as the "maybe audio" decision (no sentinel
  path), and `Iterator` adapters (`filter_map`/`filter`/`collect`) replacing a
  manual directory loop.
- Tests in `crates/nle-cli/tests/behaviour_atem.rs`; recapture CLI help parity.

## Outcome
