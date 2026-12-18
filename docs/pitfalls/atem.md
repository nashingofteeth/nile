# ATEM switcher-log import

Read before touching `crates/nle-core/src/atem.rs`, `crates/nle-cli/src/cmd/import/atem/mod.rs` or `import-atem`.

- **ATEM `.drp` is a switcher log, not a Resolve project.** Blackmagic ATEM
  live-edit `.drp` files (e.g. `261123_Amaranth.drp`) are the same JSON-lines
  log (`videoMode`, `sources`, `mixEffectBlocks`); `import-atem FILE.drp`
  accepts them directly. A binary Resolve project `.drp` is refused with the
  OTIO handoff hint: import it in Resolve and export OTIO.
- **One parser, two consumers.** `nle-core::atem::parse_log` is the single
  parser; `nile import-atem` builds a timeline from it and the course expert's
  switcher summary reuses it, so a summary cannot disagree with the import.
  Both close an open tail from `manifest_part_frames` (ISO, program part, then
  program) and the summary places parts on the concatenated show clock.
- **The log is JSON lines, not an EDL.** The header holds `sources[]` with
  `name`/`file`/`startTimecode`; each later record carries `masterTimecode`
  and `mixEffectBlocks[0].source`/`onAir`. Junk lines are skipped, but a log
  with no media header or no program cuts is refused.
- **A recording part is not a source re-declaration.** Each part's header
  re-declares the camera files with that part's own `startTimecode`; a mid-log
  state dump repeats the same media start (a still getting its file is
  single-source). Compare media start timecodes first, the filename part
  number only when either is missing — treating a re-declaration as a session
  duplicates the tail.
- **Per-session files, not the merged table.** The global source table is
  merged, so it ends up naming the last part's files. Every session keeps its
  own header's `index → file` map or part 1 imports part 2's media.
- **Cut rules.** Start from the header's program source; a later record with
  a different `source` is a cut; `onAir: false` ends the part. A part with no
  off-air marker falls back to its media/manifest length. The run-in before
  the first logged change is backfilled with the first observed source.
- **Open tails.** Camera tails close from `manifest_part_frames` (ISO → program part → program) or the probed media length; a program graphic has no camera file, so it closes from the program table only (`manifest_program_frames`). The course summary uses the same split.
- **Parts concatenate on one show timeline.** Clip source times are
  part-local (`master − part start`), so a later part starts at 0 in its own
  file. The wall-clock gap while the recorder was stopped is not a timeline
  gap.
- **Resolve in this order:** `--map NAME=PATH`, the log's file (absolute or
  beside the log), `--media` (path then basename), the clipgen manifest ISO
  for `(cam, part)`. A missing camera file is fatal and names the source.
  Program graphics/stills have no timeline model here: a closed span becomes a
  timed gap with a warning, and an open tail closes from the program part
  length in the manifest (or is skipped with a warning when unknown). The
  media-length fallback applies to camera tails only.
- **`--manifest` is optional** (`<log dir>/.clipgen/manifest.json` is picked
  up too): it supplies `timelineFps`, ISOs, and part durations for the
  no-off-air fallback. Frame-rate precedence is explicit `--fps` → project
  rate on `--append` → manifest `timelineFps` → header `videoMode`
  (`1080p24`, `1080p29.97`, `1080i59.94`, …) → refusal naming `--fps`; a
  probed media duration closes an open camera tail. Interlaced `videoMode`
  values resolve to the nominal field/rate written in the header.
- **One media group per camera**, built from its on-air clips in show order
  with part-local `file_start`. The clip audio fallback adds the part's
  `group_start - file_start` offset when a candidate crosses cuts without a
  containing base clip; an off-air candidate uses that asset's one shared
  offset, while mixed offsets refuse. Two clips may share one asset when their file
  ranges are disjoint (a camera cuts away and back). A group is skipped with a
  warning when the ranges overlap or a part runs past its asset (a too-long
  manifest tail), so a rejected group never blocks the import.
- **`--append` behaves like the EDL/OTIO importers**: it uses the project's
  frame rate and canvas, creates or reuses tracks by kind/mute, and
  re-baselines history. `--force` and `--append` conflict.
