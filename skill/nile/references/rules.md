# nile model rules

These are the invariants that make nile behave predictably. When an edit's
result surprises you, read the state back with `nile show --json` rather than
guessing.

## Project and state

- A project is one `nile.json` (validated on load and save). It holds the
  media pool, media groups, sequences/tracks/segments, annotations and
  sequence settings. It is written atomically; never edit it by hand.
- State lives with the project: history, clipboard and analysis sidecars and
  caches are under `.nile/project-<file>/` (caches are disposable). Never edit
  those files either.
- One writer: a live `nile serve` (or attached TUI) owns the project lock and
  socket. One-shot CLI edits are guarded against clobbering a newer file on
  disk; a stale revision is refused, not merged. Re-read, then retry.
- Project/history/protocol formats are versioned and incompatible: an old or
  newer file is refused rather than silently migrated. `nile --version` names
  the formats. `nile project migrate` is explicit and destructive to pre-current
  history; only run it when the user asks.
- Every write clamps clips to their media and validates invariants (unique
  ids, contiguous sides of transitions, no adjacent gaps, valid anchors, …).
  A refusal leaves the file untouched.

## Timeline addressing

- A track is a sequence of `Clip`, `Gap`, `Text` or `Adjustment` segments.
  Clip start times derive from the prefix sum: overlaps are unrepresentable.
- Tracks are **1-based** in CLI flags and the TUI (`v1`, `a1`); action-batch
  JSON and internal targets are **0-based**.
- Clip ids are unique across a sequence's tracks and stable across edits
  (except where an operation says it allocates a fresh id, e.g. the right half
  of a split). Segment indices (`--seg`) are positions and shift with edits.
- `--clip N` locates the clip's own track, so `--track` is not needed with it.
  `--at` is a timeline position (seconds or timecode); the first video track
  is the default edit track unless stated.
- Frames are 0-based and half-open: the last frame is `duration - 1/fps`.
  CLI times are parsed exactly and snapped to frames where the operation needs
  a frame position. Rational times are exact in the model; floats appear only
  at media/IPC boundaries.

## Edits ripple, sync and links

- The first video track is the **master**. Length-changing edits there (trim,
  delete, insert, gap) shift the same span on every synced track. Other video
  and audio tracks opt out with `nile track sync N off`; the base track cannot
  opt out. Overlay and audio edits otherwise stay local to their track.
- **Linked clips** (`nile link`, `nile add --linked`) are a group of clips on
  distinct tracks (A/V sync or multi-cam). Edits address the group by timeline
  position and move/link members together; members keep their own source
  spans. A group member lacking a handle refuses the whole edit.
- Trims never delete a clip. At the opposite edge they keep one frame and may
  leave a gap/ripple; resolving near a transition follows transition rules.
- Speed is a positive rational rate (CLI takes percent). Retiming ripples the
  track and reconciles linked audio/transition gaps; unsupported mismatches are
  refused.

## Transitions, effects, text

- A transition (dissolve/fade/dip) is an opaque video-only blend between two
  contiguous sides on one track, measured in frames. Edge trims address the
  neighbouring side. Deleting a side deletes the blend and restores the
  surviving side's handle. Transitions beside an animated (keyed) effect are
  refused for now.
- Effects are an ordered list on a clip or adjustment layer: crop, scale,
  offset, eq (colour), matte, image-matte, lut. Crop/scale/offset/matte values
  are percentages of the frame/canvas. Every kind can be keyed with `--at` and
  interpolates with `--ease`; neutral controls emit no extra filters. Effects
  render at export; the monitor uses a cached proxy for affected spans.
- An **adjustment layer** is a transparent segment whose effects grade the
  composite of unmuted lower video tracks during its span. It splits, trims,
  ripples and deletes like a clip; speed, extend and same-track transitions
  refuse it.
- **Text** (`nile text add/set`) is a rendered title segment. It trims, moves,
  deletes, yanks/pastes and undoes like a clip; split, speed, extend, effects
  and transitions refuse it. It is rendered through the export graph and
  proxied in the monitor.

## Sequences

- A project has one or more sequences; one is active. Actions edit the active
  sequence; `--sequence N` on read/export commands selects another without
  switching.
- `sequence derive` creates a snapshot copy (own undo, starts inactive) with
  optional fps/video/fit/canvas/preset/audio overrides; `sequence use` switches
  the active sequence. Sequence settings (`preset`, `fit`, `audio`,
  `audio-source`) are model writes but not timeline edits.
- Changing the active sequence, playhead or selection is session state, not a
  project edit; edits and undo follow the active sequence.

## Annotations and expectations

- Annotations are notes/markers/expectations, not rendered titles. Anchors
  differ: source anchors are media time, sequence anchors follow timeline
  edits, timeline anchors follow a clip/source frame. Validation refuses
  dangling anchors on save; `annotation retarget` repairs one explicitly.
- `annotation check` evaluates expectations against a rendered file/report
  and exits 0 pass, 1 fail or unverifiable, 2 error. Blends are unverifiable;
  don't sample a composite as if it were a source frame.

## Exports and compatibility

- Export is frame-exact through the ffmpeg filter graph; a single video track
  with no audio keeps the classic concat path. Sequence settings affect
  export/proxy; `--preset` overrides the tier for one run only.
- Interchange is lossy by policy where noted: `export-otio` warns and
  `--strict` refuses, EDL/OTIO importers report dropped features. Never assume
  a round-trip preserved effects, titles or transitions.
