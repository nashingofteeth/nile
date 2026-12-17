kind: ticket
status: active
area: otio
branch: feat/resolve-otio-export
parent:
blocked-by:

# Export timelines to DaVinci Resolve via OTIO

## Context

`nile export` renders media through ffmpeg, and `nile import-otio` reads
Kdenlive/OTIO timelines, but there is no timeline-interchange export. DaVinci
Resolve 18.5+ imports and exports OpenTimelineIO (`.otio`) natively in free
and Studio builds, so an OTIO exporter is the direct handoff from a nile
sequence to Resolve without parsing `.drp` binaries or depending on an external
converter. The existing proposed `T-20261210-resolve-interchange` todo
(`.drp` import / `.edl` export) stays separate; this ticket covers Resolve
OTIO export only.

## Acceptance

- [x] `nile export-otio FILE|- [--sequence N] [--strict]` exports a selected
  sequence without mutating project state (`nile.json`, histories or active
  sequence): file output is atomic, `-` writes the OTIO JSON to stdout, and
  `--sequence` targets another timeline without switching `active`.
- [x] The OTIO document is Resolve-compatible and preserves the timeline:
  `Timeline.1` with sequence name/fps and zero start, `Stack.1`, video tracks
  bottom→top then audio tracks, `Track.1` kind + `enabled = !muted`,
  `Clip.2` with `ExternalReference.1` `file://` URLs (absolute,
  percent-encoded for spaces/unicode), source/available ranges and clip
  names, and `Gap.1` for leading/interior/trailing gaps. Exact rational times
  convert through one boundary helper, including `30000/1001`.
  Proof: `cargo test -p nle-core otio_export` plus a golden JSON fixture,
  URL/path tests and a round-trip through `otio::parse`/`build`.
- [x] A `nile export-otio` CLI integration test writes a file, writes stdout
  with `-`, leaves the project bytes unchanged, selects `--sequence 2` without
  switching active, and round-trips through `nile import-otio` with the same
  cuts, gaps, track order/kinds and mute state.
- [x] Lossy mappings are typed and never silent: exhaustive classification of
  tracks/segments/effects reports a `LossyFeature` naming track, segment/clip
  id and kind for effects (static and keyed), text, transitions and non-1×
  speed in slice 1. Default export still writes with warnings on stderr;
  `--strict` refuses before writing any file with a typed error listing every
  lossy feature. Transition/text placeholders preserve timeline duration as
  gaps, and effect-bearing clips keep their picture/cut timing without the
  effect. Proof: core/CLI tests with Crop/keyed effects, text, transition and
  speed; strict leaves existing output untouched.
- [x] Slice 2 maps non-1× speed via standard `LinearTimeWarp` and teaches
  `import-otio` to read it back; transition/marker mappings are either
  faithful with tests or stay typed lossy refusals (never silently changed),
  and a Resolve-targeted fixture plus manual smoke checklist covers import,
  relink and fps/track/cut checks.
- [ ] Docs: `docs/pitfalls/otio.md`, `docs/cli.md`, README export section and
  `docs/clipgen-port.md` Resolve note; the manual Resolve smoke steps/results
  are recorded in the ticket Outcome.

## Plan

### Slice 1 — Core OTIO exporter, lossy policy and CLI

Add pure `nle-core/src/otio_export.rs` (keep `otio.rs` importer focused):
`export(project, sequence, media_base, options) -> OtioExport` with typed
`OtioExportOptions { strict }`, `LossyFeature`/`LossyKind` and
`OtioExportError`. Build standard OTIO 1.0 objects with existing
`serde_json`: Timeline/Stack/Track/Clip/Gap/RationalTime/TimeRange/
ExternalReference. Use one `Seconds`-to-`RationalTime` helper (integer frame
counts where possible, rate from project fps) and one `file://` percent
encoder; resolve relative asset paths against the project directory.

Classify every track/segment/effect with exhaustive matches:
- Clip effects: one `LossyFeature` per effect (kind + keyed bool); emit the
  clip without effects.
- Text and Transition: typed lossy features; emit a `Gap.1` of the same
  duration so later cuts keep their timeline positions.
- Speed != 1 in slice 1: typed lossy feature; emit the clip with timeline
  duration to preserve cut timing (slice 2 adds `LinearTimeWarp`).

Default export returns JSON + warnings; strict returns `Lossy(features)` and
the CLI writes nothing. Add `nile export-otio` (`cmd/export_otio.rs`,
`cli/mod.rs`, `main.rs`): read-only `Project::load`, select sequence by id
without mutating, atomic temp-file write or stdout, warnings to stderr,
summary line, no lock/server requirement beyond reading.

Tests: core serializer/golden shape, track order and mute, gaps, URL encoding,
30/1 and 30000/1001 rational conversion, sequence selection, lossy warnings
and strict refusal; CLI integration `tests/behaviour_export_otio.rs` for file,
stdout, untouched project, `--sequence`, warning/strict behavior and
`import-otio` round-trip. Docs update `docs/cli.md` and
`docs/pitfalls/otio.md`; add CLI help parity snapshots via `scripts/parity.sh
capture`.

Rust concept to teach: decide/render split (pure serializer in core, CLI
only transport); exhaustive `match` over segments/effects makes a new model
variant a compile error in the lossy policy instead of a silent drop; typed
`LossyFeature` + strict policy keeps "warn vs refuse" one data path; exact
rational time stays in the model and crosses to OTIO's numbers at one typed
boundary.

### Slice 2 — Speed, transitions, markers and Resolve fixture

Emit standard OTIO `LinearTimeWarp` for non-1× clips and parse it in
`import-otio` so nile round-trips speed; map Dissolve transitions where the
model fits cleanly (typed lossy for `FadeBlack`/unmappable cases); map
sequence point markers if Resolve smoke confirms, keeping notes/expectations
nile-only; add a Resolve-targeted golden fixture and manual import/relink
checklist.

### Slice 3 — Compatibility hardening and docs

Cover offline/missing media paths, unicode/space paths, multi-track audio and
video, long timelines; update `docs/clipgen-port.md` (`.drp` import stays
external, OTIO export is supported Resolve handoff), README and ticket
Outcome with the exact smoke result.
