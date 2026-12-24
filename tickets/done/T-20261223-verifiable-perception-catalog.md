kind: ticket
status: done
area: analysis
branch: feat/verifiable-perception
parent: T-20261217-verifiable-edit-loop
blocked-by:

# Verifiable edit loop Stage 2: perception and expectation catalog

## Context

Stage 0 reports preview evidence and Stage 1 reviews/applies it, but an expert
still needs bounded look/listen reads and named deterministic checks to judge
whether a cut matches its brief before proposing. This stage adds protocol
perception slices and a small expectation catalog without giving experts
rendering or process control.

## Acceptance

- [x] `look.sheet` renders a bounded timeline contact sheet (PPM in the
      project cache) at chosen exact times and/or video cut points, with
      timecodes/frames in the reply; caps: <=12 cells, <=6 columns, cell
      <=320x180, bounded raw image bytes; read-only (no project revision/events).
- [x] `listen.transcript` returns a bounded word/silence slice for one asset
      window (hash or unique asset transcript; <=500 words, <=100 gaps,
      <=1 h window) with exact source times and truncation flags.
- [x] `listen.levels` returns a bounded loudness/silence slice from a stored
      `audio_levels` product (<=500 windows, exact source spans, summary),
      refusing wrong/missing/oversized products cleanly.
- [x] `expectation.catalog` lists the small named catalog mapping to existing
      checks and standalone checks; `expectation.check` deterministically
      evaluates `clamp_invariants`, `sync`, `duration` and `audio_levels`
      against live project/analysis state (pass/fail/unverifiable); existing
      CV/words checks remain mapped to their `Expectation` variants.
- [x] Expert-kit wrappers expose all five methods; wire catalog/parity,
      docs, pure core tests and serve/CLI tests cover bounds, truncation,
      deterministic verdicts, wrong inputs and no-write behavior.
- [x] Docs/pitfalls and roadmap updated; full gate, review and close.

## Plan

- Add pure `nle-core::perceive` slice/sheet planners and
  `expect::catalog` static catalog + deterministic evaluator; use exact
  rational bounds and existing `Project::invariants`, audio product validation
  and Expectation names.
- Add protocol calls/replies, typed client methods and expert-kit wrappers;
  serve `look.sheet` as an owned job outside the handler lock using the
  existing `still_export_quiet`/PPM composition path, and listen/catalog as
  bounded reads.
- Update parity wire snapshot, docs (`docs/pitfalls/{analysis,annotations}.md`,
  `docs/experts.md`, `PLAN.md`), and add core/protocol/serve/kit tests.

## Outcome

## Outcome

Stage 2 landed bounded read-only perception and the named expectation catalog:
`look.sheet` renders a cached bounded PPM contact sheet at exact times/cut
points with timecodes (job outside the handler lock, <=12 cells, <=6 columns,
cell <=320x180, 4 MiB raw cap, `cache/perception/<16hex>.ppm` swept by cache
prune); `listen.transcript` returns exact bounded words/silence gaps (hash or
unique asset transcript, <=500 words, <=100 gaps, <=1 h); `listen.levels`
returns exact bounded windows/summary from an `audio_levels` product (<=500
windows, 48 MiB record cap); `expectation.catalog` lists standalone
`clamp_invariants`/`sync`/`duration`/`audio_levels` plus the seven mapped
`Expectation` checks, and `expectation.check` evaluates standalone checks
deterministically (owned job outside the lock, invalid params for malformed
input, unverifiable for missing/oversized/wrong products). Expert-kit wrappers
expose all five methods. No project revision/save/history/events on any read.

Commits: `639dc1f0` core perceive/catalog + tests, `732c8931` protocol
calls/replies/client/parity, `338b52e7` serve/CLI/kit integration + tests,
`171d3f2e` docs, `302e50e8` complexity split, `3c8e0d01` review fixes
F01.1–F05.1 + cache prune/comment follow-through.

Gate: branch `4665 passed, 0 failed, 0 ignored` (3726 default + 939 headless),
all budgets/standards/docs/clippy/rustdoc/release/demo green; local shellcheck
skipped (CI runs it). Review clean after `3c8e0d01` (one comment nit fixed in
close). Deferred: Stage 3 flagship expert/certification, Stage 4 benchmark;
owned-sheet renders sequence composite (not per-CAM rows); product freshness
is not surfaced in `listen.levels`.
