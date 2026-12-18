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

- **Dissolves and sequence point markers import back.** A `Transition.1`
  with `transition_type: SMPTE_Dissolve` between two `Clip` neighbours maps to
  a nile dissolve: the `in_offset`/`out_offset` sum is the transition duration,
  the left/right clip source tails/heads are trimmed by `offset × speed`, and
  each transition side spans `duration × neighbour_speed` from the media
  handles in `available_range`. Missing handles, non-positive neighbour spans,
  unknown transition types and non-`SMPTE_Dissolve` types warn and skip the
  transition while leaving the clips as parsed. Stack `Marker.2` entries with
  zero-duration `marked_range` become open `Anchor::Sequence` marker
  annotations (empty `name` → bare marker); non-zero duration markers, missing
  ranges and other schemas warn and skip. The inverse reconstructs the
  exporter's split offsets exactly (including dissolves on both ends of a
  clip); an export→import round-trip preserves segment order and duration and
  renumbers clip/transition ids sequentially from 1.

- **`--append` adds after the current sequence end.** Every imported track
  keeps its kind **and `enabled`/mute state**: it reuses the first unclaimed
  existing track with the same pair, otherwise creates a track with that mute
  flag. `--track N` chooses the target video track and refuses a mute
  mismatch. Targets are padded to the common end. The project's frame rate and
  canvas size win — conflicting `--fps`/`--size` values are refused — and
  `--force` conflicts with `--append`. Already-pooled clip paths are reused
  instead of re-probed. Stack point markers shift by the pre-append sequence
  end; existing annotations stay.

## Export (Resolve)

Read before touching `crates/nle-core/src/otio_export.rs` or `export-otio`.

- **OTIO is the Resolve handoff.** DaVinci Resolve 18.5+ imports `.otio`
  natively; `nile export-otio FILE|- [--sequence N] [--strict]` writes a
  `Timeline.1` with a `Stack.1` of video tracks bottom→top then audio tracks,
  `Track.1` `enabled = !muted`, `Clip.2` external `file://` references and
  `Gap.1` placeholders. Relative asset paths resolve against the real
  project directory (canonicalized for symlinks/`..`); a relative media base
  is a typed error. `file://` URLs carry the raw path (spaces, unicode and
  `#` verbatim): Resolve 21.0.2 does not percent-decode `%XX` in `target_url`
  and cancels the whole import when it sees one (its own OTIO export writes
  raw paths too). One boundary helper turns exact `Seconds` into
  `RationalTime.1` at the sequence fps (whole frame counts stay integer).
- **Ranges are timecode-absolute.** Export probes each asset's embedded start
  timecode (video `timecode` tag incl. drop-frame; BWF `time_reference`) and
  offsets both starts; missing/unreadable stays zero; `import-otio` subtracts it; zero-based ranges import offline in Resolve.
- **Speed is standard LinearTimeWarp, sized by timeline duration.** A clip
  whose rational speed is not 1× keeps its source in-point as
  `source_range.start_time`, writes `source_range.duration` as the *timeline*
  span (`Clip::duration()`, not the pre-speed source span), and carries
  `LinearTimeWarp.1 { time_scalar: speed }`. Resolve applies the scalar inside
  that span (so a 2× clip is half as long and a 0.5× clip twice as long); the
  available range stays the media length, which slow clips may exceed.
  `import-otio` reconstructs the media span as `duration * speed` and reads
  `time_scalar` into `Clip.speed`; the canonical export golden fixture
  (`fixtures/expected/export-otio.otio`) includes a 2× clip, tracks, gaps and
  a muted audio track. Verified in Resolve 21.0.2 (see the smoke notes).
- **Clip dissolves map to Transition.1.** A video-track
  `TransitionKind::Dissolve` between two immediate `Clip` neighbours qualifies
  when its `a`/`b` sides are contiguous clip spans at the neighbours' rates,
  carry the neighbours' assets/effects and have a whole-frame duration. Split
  the transition's frame count into `in = frames / 2` and `out = frames - in`;
  grow the left clip's duration and source range by `in` timeline frames, and
  grow the right clip's duration by `out` timeline frames while moving its
  source start `out * rate` earlier, then emit `Transition.1` `SMPTE_Dissolve`
  with those `in_offset`/`out_offset`. The track length and transition span
  stay identical and Resolve reads each full side through the clip's
  pre/post-roll handles (duration-less stills get an `available_range` out to
  the outgoing side's end so the handle exists). `FadeBlack`, `Dip`, black-sided/
  edge/transition-only blends and mismatched or non-contiguous sides stay
  typed-lossy same-length gaps.
- **Sequence point markers map to Stack markers.** An `AnnotationKind::Marker`
  whose anchor is `Anchor::Sequence { time }` becomes a `Marker.2` in the
  top-level `tracks` `Stack.1`: `name` is its title (empty for a bare marker),
  `color` is `BLUE`, and `marked_range` starts at the exact sequence-fps time
  with zero duration. Range/source-anchored markers, notes and expectations
  stay lossy/omitted as before.
- **Lossy is typed, never silent.** Static/keyed effects, text segments,
  unmapped transitions and non-sequence markers are `LossyFeature`s naming
  track/segment/kind (marker annotations have no track and use the annotation
  id). Default export still writes with stderr warnings: effects are dropped
  from the clip, text and unmapped transitions become same-length gaps so later
  cuts stay aligned. `--strict` returns the full list and writes no file (an
  existing output is untouched). Notes/expectations (review metadata) and
  sequence settings (canvas, fit, audio post, export preset) are nile/Resolve
  project metadata, documented as not interchange content rather than warning
  noise.
- **Read-only and atomic.** Export loads without saving or switching the active
  sequence (`--sequence` only); CLI writes atomically (symlink/mode/umask/- stdout).

### Manual Resolve smoke checklist (not run in CI)

1. In Resolve 18.5+ (free or Studio), create a project and set the timeline
   frame rate/canvas to match the nile sequence (OTIO carries fps; canvas is a
   project setting).
2. `File > Import > Timeline > OpenTimelineIO` and choose the exported
   `.otio`; create a new timeline.
3. Confirm track count/order (video bottom→top, audio last), muted audio
   track, gaps, cut positions, clip source in/out, the speed clip's timeline
   duration and mixed-rate timecoded media (e.g. 24 fps media in a 25 fps
   sequence; starts use the sequence rate, fractional when not divisible).
4. Relink any offline media and confirm the `file://` paths (spaces/unicode)
   resolve; note Resolve version and result in the ticket Outcome.

Smoke run (2026-12-17, DaVinci Resolve 21.0.2 free, macOS 27 arm64): imported
a multi-track 30 fps sequence with gaps, 2×/0.5× speed clips, trimmed
in-points, mixed 24/30 fps media, V2 overlay, muted audio and a media path
with spaces, unicode `é` and `#`. Resolve kept track order, mute state,
gap/cut positions, timeline duration and all media paths; `LinearTimeWarp`
imported as a Time Remap at the right speed (e.g. 1 s of timeline became 30
frames at 2× and 60 at 0.5×). The smoke caught two real Resolve rules now
enforced above: `source_range.duration` is the timeline span (not the media
span), and `target_url` must be raw (Resolve cancels import on percent-encoded
paths). A 2× clip with a non-zero in-point reported its source in one frame
early via Resolve's API; timeline positions and duration matched.

Mappings smoke (2026-12-17, same Resolve build): a 30 fps red/green/blue
sequence (2 s each) with a 15-frame (odd) dissolve at the red/green cut and
two sequence point markers (`Intro` at 0.5 s, bare at 3.5 s) exported with
`--strict`. Resolve imported timeline `0..165` (5.5 s), the transition as
Cross Dissolve at frames `45..60` (15 frames, offsets 7/8), clips at
`0..52`, `52..105`, `105..165`, and timeline markers at 15 and 105 with the
expected title/empty name. Resolve's API reports a zero-duration point marker
as a 1-frame duration and names a bare marker `Blue Marker` in `GetMarkers`
while its exported OTIO keeps the empty name and 1-frame range.
