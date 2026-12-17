# OTIO import pitfalls

Read before touching `crates/nle-core/src/otio.rs` or `import-otio`.

- **`--group NAME=FILE,FILE` is explicit and ordered.** `~` expands; parts
  resolve as given, then against the `.otio` directory, then by a unique
  pooled name, and a miss is fatal. Parts pool before clips, so they can
  satisfy a moved `target_url` through the pooled-name fallback. Commas
  separate parts, so a filename containing one cannot be a part.

- **Kdenlive's OTIO export has no `LinearTimeWarp`.** It encodes a rate
  conform as `source_range` in *project* frames + `available_range` in the
  *media* rate, so derive `speed = source_rate / media_rate` and source
  seconds as `frame / media_rate`. (A real 24 fps project over 29.97 fps
  media comes out as 1001/1250, not a rounded 0.8.) Standard
  `LinearTimeWarp.1` `time_scalar` is also read and multiplied into the clip
  speed; other effects still warn rather than silently changing rate.
- **Dispatch on the OTIO schema *name*, not the tag:** `OTIO_SCHEMA` is
  versioned (`Clip.1`, `Clip.2`), so match the part before the `.` over
  `serde_json::Value`; a `#[serde(tag)]` enum breaks on a version bump.
- **`Clip.2` nests media under `media_references.DEFAULT_MEDIA`** (a map),
  while `Clip.1` uses a singular `media_reference` — handle both.

- **`--append` adds after the current sequence end.** Every imported track
  keeps its kind **and `enabled`/mute state**: it reuses the first unclaimed
  existing track with the same pair, otherwise creates a track with that mute
  flag. `--track N` chooses the target video track and refuses a mute
  mismatch. Targets are padded to the common end. The project's frame rate and
  canvas size win — conflicting `--fps`/`--size` values are refused — and
  `--force` conflicts with `--append`. Already-pooled clip paths are reused
  instead of re-probed.

## Export (Resolve)

Read before touching `crates/nle-core/src/otio_export.rs` or `export-otio`.

- **OTIO is the Resolve handoff.** DaVinci Resolve 18.5+ imports `.otio`
  natively; `nile export-otio FILE|- [--sequence N] [--strict]` writes a
  `Timeline.1` with a `Stack.1` of video tracks bottom→top then audio tracks,
  `Track.1` `enabled = !muted`, `Clip.2` external `file://` references and
  `Gap.1` placeholders. Relative asset paths resolve against the real
  project directory (canonicalized for symlinks/`..`); a relative media base
  is a typed error. One boundary helper turns exact `Seconds` into
  `RationalTime.1` at the sequence fps (whole frame counts stay integer).
- **Speed is standard LinearTimeWarp.** A clip whose rational speed is not 1×
  keeps its full source range in `source_range` and carries
  `LinearTimeWarp.1 { time_scalar: speed }`; the available range is the media
  duration so slow clips stay inside their media. `import-otio` reads the
  scalar back into `Clip.speed`; the canonical export golden fixture
  (`fixtures/expected/export-otio.otio`) includes a 2× clip, tracks, gaps and
  a muted audio track.
- **Lossy is typed, never silent.** Static/keyed effects, text segments,
  transitions and marker annotations are `LossyFeature`s naming
  track/segment/kind (marker annotations have no track and use the annotation
  id). Default export still writes with stderr warnings: effects are dropped
  from the clip, text and transitions become same-length gaps so later cuts
  stay aligned. `--strict` returns the full list and writes no file (an
  existing output is untouched). Notes/expectations (review metadata) and
  sequence settings (canvas, fit, audio post, export preset) are nile/Resolve
  project metadata, documented as not interchange content rather than warning
  noise.
- **Read-only and atomic.** Export loads the project without saving or
  switching the active sequence; `--sequence` selects the source timeline
  only. The CLI writes atomically, follows an existing symlink, preserves an
  existing file's mode, honors the umask for new files and syncs before
  rename; `-` prints JSON to stdout.

### Manual Resolve smoke checklist (not run in CI)

1. In Resolve 18.5+ (free or Studio), create a project and set the timeline
   frame rate/canvas to match the nile sequence (OTIO carries fps; canvas is a
   project setting).
2. `File > Import > Timeline > OpenTimelineIO` and choose the exported
   `.otio`; create a new timeline.
3. Confirm track count/order (video bottom→top, audio last), muted audio
   track, gaps, cut positions, clip source in/out, the speed clip's timeline
   duration and mixed-rate media (e.g. 30 fps media in a 24 fps sequence;
   all `RationalTime` values use the sequence reference rate).
4. Relink any offline media and confirm the `file://` paths (spaces/unicode)
   resolve; note Resolve version and result in the ticket Outcome.
