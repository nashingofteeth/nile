kind: ticket
status: done
area: mpv-ffmpeg
branch: feat/nested-flatten-export
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 2: export graph integration

## Context
After the pure flatten resolver lands, the export graph compiler must render
nested sequences instead of refusing `CompileError::NestedSequence`.

## Acceptance
- [x] `compile_export`/`compile_audio_only`/preview-compile paths flatten the
      target sequence through the core resolver before choosing the classic or
      multi-track graph; nested base video, overlays, text/adjustments,
      transitions at legal boundaries and audio tracks render with exact timing.
- [x] Sequence settings compatibility follows the resolver; unsupported
      combinations still refuse typed with a clear error that names the nested
      segment/sequence, never silently black/silent.
- [x] Export tests (single-video classic shape where possible, multi-track
      overlays/audio, nested recursion, window trim, nested-only export) compare
      nested output against equivalent flat timelines/frame checks; existing flat
      exports stay byte-identical.
- [x] Docs/pitfalls and standards guards updated; focused/export suites and
      full gate pass; quick gate recorded.

## Plan
Adapt graph entry points to substitute the flattened timeline/settings while
keeping export specs/gain/quality behavior; route compile errors through the
resolver's typed errors.

## Outcome
Implemented export flattening in `crates/nle-ffmpeg/src/graph`: the active
sequence is resolved through `flatten_sequence` before classic/multi-track/
audio-only selection, skipping the resolver entirely (borrowed `Project`) for
flat timelines so existing graphs remain byte-identical. `Project::with_active_timeline`
builds the immutable flattened view; `CompileError::NestedSequence` is replaced
by `CompileError::Flatten(FlattenError)` (typed messages naming sequence,
segment and field where available). Still and normalize-measurement helpers
flatten before clearing audio post/normalize, `audio_post_filter_with_gain`
flattens, and the chunk scheduler keeps nested exports in one pass.

Code/docs commits: `3e3ffd91` (export graph + unit tests) and `888128f3`
(CLI parity tests, docs and standards). `PITFALLS.sequences.045` updated and
`PITFALLS.sequences.047` added citing the graph and CLI tests; PLAN totals
updated to 437 rules (411 enforced, 26 rationale). `docs/pitfalls/sequences.md`
stays within its 41-line ceiling.

Verification: focused suites passed (nle-core flatten, nle-ffmpeg graph 77,
nested export/CLI/proxy/preview tests); full `cargo test --locked` workspace
4,183 passed / 0 failed / 0 ignored; headless
`cargo test --locked -p nile --no-default-features` 1,089 passed / 0 failed /
0 ignored; clippy default + headless `-D warnings`, rustdoc `-D warnings`,
fmt, line/doc/complexity budgets, standards, boundaries, docs-paths, tickets,
contract tests and `git diff --check` all passed. Quick gate
(`scripts/check.sh --quick`): 5,272 passed, 0 failed, 0 ignored
(not run by this slice per instruction).

Review fixes (commit `5556bd6c`):
- F1.1 `RenderReport::try_build` flattens the active nested view so export/job
  reports map frames to child sources (flat timelines stay borrowed);
  `write_report`/job paths handle the typed refusal as a report warning.
- F1.2 documented and tested the nested chunk-scheduler single-pass fallback
  (`--parallel 2` reports the skip reason and matches single-pass bytes).
- F1.3 `audio_post_filter(_with_gain)` and `measure_normalize_gain(_with)` now
  return `Result<_, FlattenError>`, updating scheduler/export/still callers so
  invalid nested plans never collapse into `Ok(None)`.
- F1.4 `proxy_for_with` refuses nested segments typed (`ProxyError::NestedSequence`)
  before cache lookup and `ensure_audio_master` refuses nested timelines typed
  until slice 3 adds child-content hashing/cache invalidation; docs note the
  slice-3 boundary and `PITFALLS.sequences.047` cites the new guards.

Second re-review fixes (commit `276b628b`):
- F2.1 `EvidenceBundle::build` returns `Result<Self, IntentError>` with a
  typed `IntentError::Flatten`; expectation evaluation uses
  `RenderReport::try_build` and `intent.preview` refuses invalid nested plans
  as invalid-params without poisoning the server worker.
- F2.2 `RenderReport::try_build` remaps fresh flatten ids through
  `FlattenedTimeline.origins` back to real clip/transition/text leaf segment
  ids (adjustment remains transparent); flat reports stay unchanged and CLI
  reports keep child clip ids 7/8/9.
- F2.3 removed stale "reports skip it" wording from `docs/pitfalls/sequences.md`
  and `docs/history.md`; standards guards cite the new report/intent tests.
- Verification after F2: full workspace 4,186 passed / 0 failed / 0 ignored;
  headless nile 1,091 passed / 0 failed / 0 ignored; clippy default+headless,
  rustdoc, fmt, budgets, standards, boundaries, docs-paths, tickets, contract
  tests (93 passed) and diff check all passed. Quick gate not run per instruction.
