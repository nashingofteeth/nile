kind: ticket
status: active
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

- [ ] `look.sheet` renders a bounded timeline contact sheet (PPM in the
      project cache) at chosen exact times and/or video cut points, with
      timecodes/frames in the reply; caps: <=12 cells, <=6 columns, cell
      <=320x180, bounded raw image bytes; read-only (no project revision/events).
- [ ] `listen.transcript` returns a bounded word/silence slice for one asset
      window (hash or unique asset transcript; <=500 words, <=100 gaps,
      <=1 h window) with exact source times and truncation flags.
- [ ] `listen.levels` returns a bounded loudness/silence slice from a stored
      `audio_levels` product (<=500 windows, exact source spans, summary),
      refusing wrong/missing/oversized products cleanly.
- [ ] `expectation.catalog` lists the small named catalog mapping to existing
      checks and standalone checks; `expectation.check` deterministically
      evaluates `clamp_invariants`, `sync`, `duration` and `audio_levels`
      against live project/analysis state (pass/fail/unverifiable); existing
      CV/words checks remain mapped to their `Expectation` variants.
- [ ] Expert-kit wrappers expose all five methods; wire catalog/parity,
      docs, pure core tests and serve/CLI tests cover bounds, truncation,
      deterministic verdicts, wrong inputs and no-write behavior.
- [ ] Docs/pitfalls and roadmap updated; full gate, review and close.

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
