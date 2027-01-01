kind: ticket
status: done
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
- [x] F01.1: OTIO parse accepts audio-only timelines (skips an empty video
      track, refuses only when no content tracks remain) and build restores or
      creates the empty base video track, with core test and CLI guard
      `export_otio_round_trips_an_audio_only_timeline` in
      `crates/nle-cli/tests/behaviour_export_otio.rs` (and/or core otio test).
- [x] F01.2: `--bake-effects` publish is transactional across the media
      directory and OTIO output: the previous media directory is moved aside
      and restored if the OTIO write fails, new temp/backup directories are
      cleaned, and successful publish removes the backup; guard
      `export_otio_bake_write_failure_preserves_previous_media` in
      `crates/nle-cli/tests/behaviour_export_otio.rs`.
- [x] F01.3: `ExportSpec` separates input seeking from preview quality; bake
      sets deliverable preview quality (`preview: false`) while still seeking,
      and guard `export_otio_bake_uses_deliverable_keyed_quality` proves the
      compiled bake graph uses the 2x keyed factor.
- [x] F01.4: `docs/pitfalls/atem.md` lists only real ATEM guard files/tests,
      and the maintenance contract suite verifies those doc guard paths
      resolve and reference ATEM tests.
- [x] Focused tests, core/ffmpeg/CLI suites, clippy, fmt, line/complexity,
      doc, standards, tickets and diff checks pass; quick gate passes.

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
- Branch `fix/audit-s18-interchange`, commits `999d4489..d8bc25cf` plus
  this ticket-close commit: `999d4489` (claim), `833e5f30` (F01.1 OTIO
  audio-only round-trip), `0d968a4b` (F01.3 seek vs preview quality),
  `36564810` (F01.2 transactional bake publish), `d8bc25cf` (F01.4 ATEM doc
  guards + citation test).
- F01.1: `otio::parse` no longer requires a video track; it refuses only when
  no non-empty track remains (`NoTracks`), and `build_resolved` prepends an
  empty base video track when the document has no video track, matching the
  EDL audio-only shape. Removed the obsolete `OtioError::NoVideo`. Guards:
  `otio::tests::an_audio_only_document_builds_with_an_empty_base_video_track`,
  `otio::tests::a_timeline_with_only_empty_tracks_is_refused`, and
  `export_otio_round_trips_an_audio_only_timeline`.
- F01.2: `Baked::publish_and_write` stages the previous `.otio-media` as a
  unique backup, publishes new media, writes the OTIO atomically, then removes
  the backup on commit; publish/write failures roll back to the old directory
  and `Drop` rolls back uncommitted state and sweeps temps. `Baked::new`
  keeps `bake_effect_spans` within the 120-line complexity budget. Guard:
  `export_otio_bake_write_failure_preserves_previous_media`.
- F01.3: `ExportSpec` now has separate `preview` (1x/2x keyed quality and
  normalize measurement) and `seek` (input `-ss`/`-copyts`) fields; previews
  and bake seek, plain deliverables do not, and bake sets `preview: false` so
  keyed spans compile at the 2x deliverable factor. Guard:
  `graph::export::tests::seeking_is_independent_of_preview_quality` and
  `export_otio_bake_uses_deliverable_keyed_quality` (wrapped ffmpeg captures
  the compiled bake graph and asserts `scale=640:480` for 320x240 media).
  Moved the timecode/symlink/path OTIO tests to
  `crates/nle-cli/tests/behaviour_export_otio_paths.rs` to keep
  `behaviour_export_otio.rs` under the line budget and updated
  `PITFALLS.otio.008`'s citation path.
- F01.4: `docs/pitfalls/atem.md` now cites `atem.rs`, `atem/dve.rs`,
  `atem/overflow_tests.rs` tests and the three `behaviour_atem*.rs` files
  instead of the unrelated `action/tests/parse_*`; the maintenance contract
  suite adds `test_atem_doc_guards_resolve_to_atem_tests` checking every cited
  `.rs` guard exists, contains `#[test]`, is ATEM-related and rejects
  wildcards.
- Docs: `docs/pitfalls/otio.md` records audio-only round-trip, bake
  deliverable keyed quality with seeking, and transactional media/output
  publish.
- Verification observed: focused guards pass; `cargo test --locked -p
  nle-core` 1,143 passed, 0 failed, 0 ignored; `cargo test --locked -p
  nle-ffmpeg` 158 passed, 0 failed, 0 ignored; `cargo test --locked -p nile`
  1,633 passed, 0 failed, 0 ignored (79 test binaries); `cargo test --locked
  -p nile --no-default-features` 1,051 passed, 0 failed, 0 ignored (79
  binaries); `cargo clippy --locked --all-targets -- -D warnings` and the
  headless `nile` clippy pass; `RUSTDOCFLAGS="-D warnings" cargo doc --locked
  --no-deps` pass; `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
  `scripts/complexity-budget.sh`, `scripts/doc-budget.sh` (31 docs, 4,682
  lines), `scripts/standards.sh` (434 rules: 408 enforced, 0 enforceable, 0
  code-shape, 26 rationale), `scripts/standards-boundaries.sh`,
  `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` (91 tests)
  and `git diff --check` pass.
- Quick gate (`scripts/check.sh --quick`): 5,123 passed, 0 failed, 0 ignored.
- Review fixes (commit `9ffa1dc6`, plus this ticket follow-up):
  - F01.1: `test_atem_doc_guards_resolve_to_atem_tests` now uses
    `is_atem_guard` with a whole-token `atem` match (`(?<![A-Za-z])atem(?![A-Za-z])`)
    over path and text, so ffmpeg `atempo` cannot satisfy it; negative fixtures
    reject both an unrelated `effects.rs` containing `atempo` and an
    `atempo.rs` filename.
  - F01.2: `export_otio_bake_strict_failure_leaves_no_media_and_rebake_sweeps_stale`
    changes clip 1's scale between bakes, asserts the re-rendered span bytes
    replace the old media, asserts only `.out.otio-media` remains after a
    successful bake (catching `.bak-*` or temp leftovers if commit cleanup is
    removed), and asserts an effect-less re-bake leaves no media sibling.
  - F01.3: `ExportPlan::input_starts` and `track.rs` `Inputs` docs now describe
    `ExportSpec::seek` as orthogonal to preview keyed quality, noting a
    deliverable bake can seek without lowering quality.
  - F01.4: `docs/cli.md`'s `import-otio` help notes that audio-only OTIO needs
    `--size WxH` for the export canvas like the adjacent EDL example, with the
    doc line count unchanged (486).
  - Review-fix verification observed: focused
    `test_atem_doc_guards_resolve_to_atem_tests`,
    `export_otio_bake_strict_failure_leaves_no_media_and_rebake_sweeps_stale`
    and `export_otio_bake_write_failure_preserves_previous_media` pass;
    `cargo clippy --locked -p nle-ffmpeg -p nile --all-targets -- -D warnings`,
    `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
    `scripts/complexity-budget.sh`, `scripts/doc-budget.sh` (31 docs, 4,682
    lines), `scripts/standards.sh` (434 rules), `scripts/tickets.sh check` and
    `git diff --check` pass; quick gate (`scripts/check.sh --quick`): 5,123
    passed, 0 failed, 0 ignored.
- Doc review follow-up (commit `1a11b9d6`, plus this ticket follow-up):
  - F01.1: `ExportSpec::preview` now documents that it covers both 1x keyed
    quality and skipping the programme-wide normalize measurement
    (`should_measure_normalize`), while input seeking stays orthogonal via
    `ExportSpec::seek`.
  - F02.1: `docs/pitfalls/otio.md`'s export guard pointer now names
    `crates/nle-cli/tests/behaviour_export_otio_paths.rs` beside
    `behaviour_export_otio.rs`, covering the moved timecode/symlink/path
    guards while keeping the file at 13 lines.
  - Doc-review verification observed: `cargo fmt --all -- --check`,
    `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`,
    `scripts/doc-budget.sh` (31 docs, 4,682 lines), `scripts/standards.sh`
    (434 rules: 408 enforced, 0 enforceable, 0 code-shape, 26 rationale),
    `scripts/tickets.sh check` and `git diff --check` pass. Quick gate was
    not rerun per review instruction.
