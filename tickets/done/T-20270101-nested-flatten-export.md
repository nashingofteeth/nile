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

Verification: focused suites passed (nle-core flatten 16, nle-ffmpeg graph 76,
nile `behaviour_export` + `behaviour_nested_export` 27); full
`cargo test --locked` workspace 4,178 passed / 0 failed / 0 ignored; headless
`cargo test --locked -p nile --no-default-features` 1,085 passed / 0 failed /
0 ignored; clippy default + headless `-D warnings`, rustdoc `-D warnings`,
fmt, line/doc/complexity budgets, standards, boundaries, docs-paths, tickets,
standards maintenance contract and `git diff --check` all passed. Quick gate
pending primary (not run by this slice per instruction).
