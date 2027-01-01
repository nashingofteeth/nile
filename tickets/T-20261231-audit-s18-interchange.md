kind: ticket
status: active
area: tooling
branch: fix/audit-s18-interchange
parent:
blocked-by:

# Fix S18 interchange audit findings

## Context
The S18 interchange audit (ATEM, OTIO, EDL and detection) found four issues:
- F01.1: an audio-only nile timeline cannot round-trip its own OTIO export:
  export writes an empty V1 plus A1, parse skips empty tracks, then refuses
  because no video track remains (`OtioError::NoVideo`).
- F01.2: `--bake-effects` publishes `.otio-media` by deleting the previous
  directory and renaming the new one before the OTIO atomic write; if the OTIO
  write fails, cleanup removes the new directory and the previous media is
  lost.
- F01.3: `--bake-effects` renders spans with `ExportSpec { preview: true }`,
  so keyed passes use 1x preview quality even though baked media is a
  deliverable. Input seeking must be separated from preview quality so bake
  can seek while compiling 2x deliverable keyed passes.
- F01.4: `docs/pitfalls/atem.md` cites `crates/nle-core/src/action/tests/parse_*`
  in its Guards list, files that do not reference ATEM; actual ATEM guards are
  the `atem.rs`/`atem/dve.rs`/`atem/overflow_tests.rs` tests and
  `behaviour_atem*.rs`.

## Acceptance
- [ ] F01.1: OTIO parse accepts audio-only timelines (skips an empty video
      track, refuses only when no content tracks remain) and build restores or
      creates the empty base video track, with core test and CLI guard
      `export_otio_round_trips_an_audio_only_timeline` in
      `crates/nle-cli/tests/behaviour_export_otio.rs` (and/or core otio test).
- [ ] F01.2: `--bake-effects` publish is transactional across the media
      directory and OTIO output: the previous media directory is moved aside
      and restored if the OTIO write fails, new temp/backup directories are
      cleaned, and successful publish removes the backup; guard
      `export_otio_bake_write_failure_preserves_previous_media` in
      `crates/nle-cli/tests/behaviour_export_otio.rs`.
- [ ] F01.3: `ExportSpec` separates input seeking from preview quality; bake
      sets deliverable preview quality (`preview: false`) while still seeking,
      and guard `export_otio_bake_uses_deliverable_keyed_quality` proves the
      compiled bake graph uses the 2x keyed factor.
- [ ] F01.4: `docs/pitfalls/atem.md` lists only real ATEM guard files/tests,
      and the maintenance contract suite verifies those doc guard paths
      resolve and reference ATEM tests.
- [ ] Focused tests, core/ffmpeg/CLI suites, clippy, fmt, line/complexity,
      doc, standards, tickets and diff checks pass; quick gate not run (left
      for the primary session after merge).

## Plan
- Change OTIO parse to accept a document whose remaining non-empty tracks are
  audio, and have build prepend an empty base video track when the document
  has no video track, mirroring the EDL audio-only shape.
- Split `ExportSpec` into `preview` (keyed quality and normalize measurement)
  and `seek` (input `-ss`/`-copyts`); keep preview callers seeking, deliverable
  exports not seeking, and bake seeking at deliverable quality.
- Make bake publish stage the previous media dir as a backup, publish new
  media, write the OTIO atomically, then remove the backup; roll back the old
  media on any write/publish error, with Drop cleanup as a backstop.
- Rust concept: model the publish as a small transaction state (unpublished /
  published / committed) so every error path restores the prior directory,
  and keep orthogonal axes (`preview` quality vs `seek` input strategy) as
  separate typed fields instead of overloading one bool.
- Add focused core/CLI/graph guards and update `docs/pitfalls/otio.md` and
  `docs/pitfalls/atem.md`; extend the standards maintenance contract for the
  ATEM guard citation.

## Outcome
