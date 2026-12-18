kind: ticket
status: active
area: otio
branch: fix/otio-media-timecode
parent:
blocked-by:

# Export OTIO media ranges at the file's embedded start timecode

## Context

`nile export-otio` writes `available_range` and `source_range` starting at
zero. Resolve compares those target timecodes with the source file's embedded
timecode; camera media that starts at e.g. `11:26:19:20` lands offline with
"No overlap between specified target timecodes" even when the path and folder
are correct (Amaranth, 2026-12-17). The exporter needs each asset's embedded
start timecode as a media origin; Resolve's own OTIO export uses
timecode-absolute ranges.

## Acceptance

- [ ] `nile export-otio` probes each referenced asset's embedded start timecode
  (video `timecode` tag at the video frame rate, including drop-frame `;`;
  BWF/WAV `time_reference` samples divided by sample rate) and offsets both
  `available_range.start_time` and `source_range.start_time` by that origin.
  Assets without a timecode or unreadable media keep origin zero.
  Proof: `cargo test -p nle-ffmpeg start_timecode`, `cargo test -p nle-core
  otio_export`, and a CLI behaviour test exporting a real ffmpeg clip with
  `-timecode 11:26:19:20` asserts `start_time` frames include the origin.
- [ ] `import-otio` normalizes `source_range.start_time` against
  `available_range.start_time` so a timecode-absolute export round-trips to
  the same zero-based clip ranges; dissolves still validate against the
  normalized available range.
  Proof: `cargo test -p nle-core otio_export::tests::media_start_timecode` and
  `cargo test -p nle-core otio::tests::build_normalizes_available_origin`.
- [ ] Docs explain the Resolve timecode rule and the export-time probe.
- [ ] `CHECK_SKIP_INSTALL=1 scripts/check.sh` passes on the branch.

## Plan

Keep nile's project schema and pure exporter unchanged in shape: the CLI
collects a `BTreeMap<asset id, Seconds>` of media origins with a new
`nle-ffmpeg::start_timecode` probe helper, and calls
`export_otio_with_origins`; `export_otio` stays the zero-origin wrapper for
existing callers/tests. The exporter adds the origin when emitting both
ranges, and the importer subtracts the available-range start when reading a
clip, preserving standard OTIO relative source time.

Rust concepts to teach: keep process probing at the CLI boundary and pass
plain data into the pure serializer; an explicit `BTreeMap` of origins makes
the dependency injectable in core tests; exact `Seconds` arithmetic carries
timecode frames through media fps to sequence fps without float drift.

## Outcome
