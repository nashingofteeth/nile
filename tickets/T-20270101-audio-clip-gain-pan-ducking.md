kind: ticket
status: proposed
area: mpv-ffmpeg
branch:
parent:
blocked-by:

# Per-clip audio gain, pan, fades and ducking

## Context
Audio editing is mostly sequence-level today: `AudioSettings` programme fades,
`LOUDNORM_FILTER`, export `--gain-db`, and sequence `audio_source` `Mix`/`Tracks`.
The effect stack is video-only, so a clip cannot carry gain/pan envelopes or
duck under another track. This is the audio counterpart of keyed video effects.

## Acceptance
- [ ] Audio-bearing clips and audio tracks can carry keyed gain (dB or
      linear, checked rationals/ints), constant-power pan, and optional linear
      fade-in/out; neutral values emit no extra filters and the single-track
      no-effect export stays byte-identical.
- [ ] Model + actions: add/edit/delete/clear via the effect command family or
      a sibling `:audio` form, keyframe editor parity (keys, easing, nudge),
      undoable one entry per edit, with `Project::invariants` refusing invalid
      values; project/history version bump and `nile project migrate`.
- [ ] A ducking link selects a source track (sidechain) so a target track's
      gain follows the source envelope with threshold/ratio/attack/release
      constants; invalid targets or cycles are typed refusals.
- [ ] Export graph applies the audio chain per clip/track (`volume`,
      `pan`/`stereotools`, `afade`, `sidechaincompress` or an explicit
      measured alternative), proxies match export measurements, and muted or
      `Tracks` audio-source paths stay consistent.
- [ ] Measurable verification: an audio-measurement check (RMS/peak at sample
      offsets, like existing analysis products) proves gain/pan/fade/duck
      effects within tolerance; tests in `nle-core`, `nle-ffmpeg` graph tests,
      `behaviour_export_audio*`, and `scripts/standards-boundaries.sh` argv
      guards stay green.
- [ ] Docs: `docs/pitfalls/mpv-ffmpeg.md` and `docs/pitfalls/atem.md` (audio
      path) updated; `nile effect --help` and `:help` cover the entry points.

## Plan
- Decide whether audio treatments reuse `Effect` (with kind-level video/audio
  applicability) or a separate `AudioEffect` list on clips/tracks; reusing
  `Effect` means every match must handle audio-inapplicable kinds, so weigh
  that against a second enum.
- Land in slices: core model + invariants, actions/TUI form, export filters,
  proxy parity, ducking, CV/measurement check.
- Rust concept to teach: encoding units/range in newtypes (`GainDb`, `Pan`)
  and exhaustive matches when an enum grows a second domain.

## Outcome
