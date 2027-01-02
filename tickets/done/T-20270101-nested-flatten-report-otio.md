kind: ticket
status: done
area: sequences
branch: feat/nested-flatten-report-otio
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 4: report/CV mapping and OTIO output

## Context
Slice 2 made reports map nested spans through the flattened view with the real
child leaf clip/blend/text ids, but they still lack `(root nested segment,
child sequence, source clip)` provenance (leaf ids can collide across root and
child) and OTIO export still emits a lossy gap/strict refusal. Nested rendering
needs full output-frame provenance and a deliberate OTIO mapping decision.

## Acceptance
- [x] Render reports record nested source provenance through the flatten origin
      map so CV checks/resolution map output frames to `(root nested segment,
      child sequence, source clip)` deterministically, including trimmed windows
      and recursive nesting.
- [x] `nile show`/report summaries and sequence settings reflect nested spans
      consistently; TUI/report drift covered by tests.
- [x] Decide and implement OTIO nested output: map nested segments to
      OTIO `Stack`/`Track` (with round-trip tests) or keep typed lossy refusal
      with explicit documented policy and tests.
- [x] Docs/standards guards updated; focused/full suites pass; quick gate
      5,322 passed.

## Plan
Use flatten origins in render report metadata; extend report/proxy source
mapping; choose OTIO mapping after checking Resolve/read-back constraints.

## Outcome
Implemented on `feat/nested-flatten-report-otio` in commits
`1a5466e1..e19da315` (plus this ticket-close commit).

- Flatten provenance: `SegmentOrigin` now carries a root-to-leaf
  `Vec<NestedStep>` (nested segment id, child sequence id, effective child
  window) beside the leaf sequence/segment; flat root leaves keep an empty
  chain and compact origins. Recursive/trimmed windows and repeated siblings
  keep distinct root identities.
- Report v4: `REPORT_VERSION = 4`; nested `FrameSpan`/`FrameLocation` carry
  optional `origin: Option<SegmentOrigin>` (root-level and flat spans omit it,
  flat reports stay compact). CV resolution walks the chain through the live
  project, so colliding segment ids (1/7 root and child) resolve per sequence;
  root time maps via original segment windows to leaf clip-local time and
  adjustment stacks apply leaf→root in flatten order. `work_in_frame`,
  `subject_in_frame`, `crop_stable` and `no_sliver` run identity use provenance
  through the shared `expect/source.rs` helper; `nile annotation check` uses the
  same pure seam. `RenderReport::summary` appends `(N nested)` only when nested
  spans exist.
- Summaries/TUI/settings: `nile show`, `sequence ls`, TUI sequence details and
  the settings panel `nested` row count direct nested spans (duration summed,
  no recursive double count); `SequenceSummary` adds additive skipped-when-zero
  `nested`; report summary counts flattened nested spans. Drift tests cover
  show/header, settings row, sequence details, timeline band id and protocol
  summary.
- OTIO decision (B, deliberate): OTIO/Resolve has no sequence-reference-with-
  trim-window item and nested `Stack`/`Track` compositions are not a Resolve
  interchange shape. `Segment::Sequence` remains a same-length typed lossy
  `Gap.1` with `LossyKind::NestedSequence` warning naming track/segment;
  `--strict` refuses naming the nested segment; `import-otio` warns on nested
  `Stack`/`Track` and skips them. Docs (`docs/pitfalls/otio.md`,
  `sequences.md`, `render-report.md` within budgets) and tests cover both
  export modes and import warning.
- Docs/standards: render report v4, sequences, history, clipgen-port and
  standards guards updated (rule count unchanged at 437: 411 enforced, 0
  enforceable, 0 code-shape, 26 rationale; PLAN totals unchanged).

Verification: focused core flatten/report/expect/OTIO, store report, protocol
summary, CLI nested/export-otio suites passed; full
`cargo test --locked --workspace` 4,213 passed / 0 failed / 0 ignored;
headless `cargo test --locked -p nile --no-default-features` 1,105 passed /
0 failed / 0 ignored; clippy default + headless `-D warnings`, rustdoc
`-D warnings`, fmt, line/complexity/doc budgets, standards, boundaries,
docs-paths, version-check, tickets, scripts contract tests (112 passed) and
`git diff --check` passed. Quick gate (`scripts/check.sh --quick`): 5,322 passed, 0 failed, 0 ignored.

Review fixes (commit `9d7cf018`):
- F01.1: `Timeline::slice_range` rebases keyed clip effect origins on a
  trimmed head via `Clip::rebase_crop_keys` (all Effect kinds, authored keys
  kept, static effects unchanged), matching trim-in and proxy `trim_segment`;
  flattened nested windows, chunk slices and preview/proxy slices now render
  frame 0 on the same authored key CV geometry resolves without double
  rebasing. Guard:
  `expect::tests::nested::work_in_frame_matches_flattened_trimmed_clip_keyframes`
  plus `timeline::tests::model::slice_range_rebases_keyed_clip_origins_like_a_trim_in`.
- F02.2: `no_sliver` `RunId` is narrowed to owning leaf sequence + clip/blend/
  text id instead of the full nested chain, so adjacent sibling windows of
  one leaf clip merge as a continuous run while root/child id collisions stay
  split; `Run` retains first-span provenance for crop lookup. Guard:
  `expect::tests::nested::no_sliver_merges_adjacent_sibling_windows_of_one_leaf_clip`
  (colliding-id split guard retained).
- F03.3: `docs/pitfalls/sequences.md` guard list now names the slice-4 guard
  files (`flatten/tests/provenance.rs`, `report/nested_tests.rs`,
  `expect/tests/nested.rs`, `cli/tests/project.rs`,
  `tui/tests/settings_panel.rs`, `tui/tests/render/timeline.rs`,
  `protocol/tests/wire_call.rs`) within its 41-line ceiling; standards guards
  cite the new tests and `docs/history.md`/`render-report.md` updated.

Verification after review fixes: focused flatten/report/expect/timeline/OTIO,
proxy slice, schedule and CLI nested/export-otio suites passed; full
`cargo test --locked --workspace` 4,216 passed / 0 failed / 0 ignored;
headless `cargo test --locked -p nile --no-default-features` 1,105 passed /
0 failed / 0 ignored; clippy default + headless `-D warnings`, rustdoc
`-D warnings`, fmt, line/complexity/doc budgets, standards (437; 411
enforced, 26 rationale), boundaries, docs-paths, version-check, tickets,
scripts contract tests (112 passed) and `git diff --check` passed. Quick gate (`scripts/check.sh --quick`): 5,322 passed, 0 failed, 0 ignored.

Fourth review fix (commit `625381c6`):
- F04.4: `crop_stable` no longer reuses a merged `no_sliver` run's first-span
  provenance across sibling nested windows. It now groups overlapping
  frame-map spans by owning leaf sequence, clip id and affine root→clip-local
  delta, and checks each distinct mapping only over the clip-local window it
  actually renders. Repeated/reversed sibling windows therefore check only
  rendered passes, while continuous ascending siblings still share one group
  and check boundary/ramp transitions. `Run` dropped its crop-only provenance.
  Guard: `expect::tests::nested::crop_stable_checks_repeated_sibling_windows_at_each_span_time`
  (repeated safe [0,1) pass even with dangerous 1..2 key, reverse-order
  dangerous 0..1 fail, continuous ascending dangerous 1..2 fail); docs
  (`render-report.md`) and standards guard updated.

Verification after F04.4: focused core expect/report/flatten/timeline/OTIO and
CLI nested/export-otio suites passed; full `cargo test --locked --workspace`
4,217 passed / 0 failed / 0 ignored; headless
`cargo test --locked -p nile --no-default-features` 1,105 passed / 0 failed /
0 ignored; clippy default + headless `-D warnings`, rustdoc `-D warnings`,
fmt, line/complexity/doc budgets, standards (437; 411 enforced, 26 rationale),
boundaries, docs-paths, version-check, tickets, scripts contract tests (112
passed) and `git diff --check` passed. Quick gate (`scripts/check.sh --quick`):
5,322 passed, 0 failed, 0 ignored.
