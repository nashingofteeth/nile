kind: ticket
status: done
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

- [x] `nile export-otio` probes each referenced asset's embedded start timecode
  (video `timecode` tag at the average/video frame rate, including drop-frame
  `;`; BWF/WAV `time_reference` samples divided by sample rate) and offsets both
  `available_range.start_time` and `source_range.start_time` by that origin.
  Assets without a readable timecode keep origin zero; an unreadable/missing
  file also warns on stderr.
  Proof: `cargo test -p nle-ffmpeg probe::tests`, `cargo test -p nle-core
  otio_export`, and CLI behaviour tests covering real `-timecode
  11:26:19:20` MP4, BWF WAV and missing-media zero-origin warning.
- [x] `import-otio` normalizes `source_range.start_time` against
  `available_range.start_time` so a timecode-absolute export round-trips to
  the same zero-based clip ranges (fractional mixed-rate starts included);
  dissolves still validate against the normalized available range, and a
  source range starting before the available origin is a typed refusal.
  Proof: `cargo test -p nle-core otio::` plus `media_start_timecode` in
  `otio_export::tests`.
- [x] Docs explain the Resolve timecode rule and the export-time probe.
- [x] `CHECK_SKIP_INSTALL=1 scripts/check.sh` passes on the branch.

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

Landed on `fix/otio-media-timecode` in commits `6be91334` (core origins and
importer normalization), `9fb0d3b3` (ffprobe start-timecode helper and CLI
probe), `96f152e7` (docs/standards) and `fd00f8be` (review fixes), plus the
ticket-closing commit.

- `nle-ffmpeg::start_timecode` reads a video `timecode` tag at the stream's
  average frame rate (falling back to `r_frame_rate` when average is zero),
  handles `;` drop-frame and BWF/WAV `time_reference` samples ÷ sample rate.
- The CLI probes only assets used by the selected sequence, passes a
  `MediaOrigins` map to pure `export_otio_with_origins` (existing `export_otio`
  stays zero-origin), and warns with zero origin when a referenced file cannot
  be probed. `import-otio` subtracts the available origin, normalizes the
  available range and refuses a source before the origin.
- Amaranth diagnosis: the exported OTIO had 0-based ranges while all four
  24 fps camera files carry embedded timecode `11:26:19:20`; Resolve logged
  "No overlap between specified target timecodes". A corrected export was
  written beside the project as `/Volumes/LGM_VIDEO_3/261123_Amaranth/261123_Amaranth_tc.otio`
  (original preserved) and matches the fixed exporter output.
- Verification: `CHECK_SKIP_INSTALL=1 CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4
  nice -n 10 scripts/check.sh` on `fd00f8be`: `tests (default): 3296 passed`,
  `tests (headless): 814 passed`, `test totals: 4110 passed, 0 failed,
  0 ignored`, plus fmt, clippy, docs, budgets, standards, release build and demo.
- Residual risk: Resolve smoke with timecoded media (24/29.97 DF/23.976 and
  mixed-rate fractional starts, BWF WAV) remains manual; the original Amaranth
  import log and the fixed geometry (starts inside `11:26:19:20..12:23:44:13`)
  confirm the root cause.
