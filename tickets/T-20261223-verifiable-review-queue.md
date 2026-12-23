kind: ticket
status: active
area: intents
branch: feat/verifiable-review-queue
parent: T-20261217-verifiable-edit-loop
blocked-by:

# Verifiable edit loop Stage 1: TUI review queue

## Context

Stage 0 added pure `EvidenceBundle` previews and `nile intent preview`. The TUI
`:intent` panel still lists summaries only, cannot apply, and has no way to
compare proposals built on the same base. Stage 1 makes the panel the human
review queue: inspect evidence, accept as one undoable edit, reject/annotate,
and name stale conflicts without opening `nile.json`.

## Acceptance

- [ ] `:intent` renders the selected proposal's preview evidence: structured
      diff, playhead/anchor consequence, expectation verdicts
      (`pass`/`fail`/`unverifiable`), and bounded stills/contact-sheet/audio/
      report refs. Preview stays read-only and refreshes on selection/reload.
- [ ] `enter` accepts the selected reviewable intent through the shared
      `Session::apply_intent` CAS/one-undo path, refreshes the TUI project,
      playhead, monitor/caches and intent list, and reports applied/no-op or
      warnings; `a` approve, `s` skip and `x` reject/note stay local store
      operations only.
- [ ] Reject enters a reason composer and stores the reason; `n` edits a human
      review note persisted on the intent (`review_note`, additive serde field
      and `intent.annotate`/session path) and shown in the panel.
- [ ] A stale proposal's preview and accept refusal name the revision conflict
      (`intent #id`, built-on/live revisions) without mutating the project;
      remote conflicts preserve the typed expected/actual data.
- [ ] Proposals sharing a base revision are listed as alternates and
      `tab`/`shift-tab` cycles through them for comparison.
- [ ] Tests cover evidence rendering, apply + undo, composer note/reject,
      stale refusal, alternates, protocol annotate, and wire/CLI parity; docs,
      guards and full gate updated.

## Plan

- Add `review_note` to core `Intent`, human-only `annotate`, validation/cap,
  `IntentSummary`/wire `intent.annotate`, serve/session/client plumbing and
  typed remote conflict formatting.
- Extend `IntentsState` with cached selected preview/review and composer;
  refresh on open/selection/reload; add `enter` accept/apply with TUI refresh,
  `tab`/`shift-tab` alternate cycling, `x` reject composer, `n` note composer.
- Render evidence sections in `panels/intent.rs` with concise bounded lines;
  update hints/README/docs and parity snapshots.
- Core/protocol/serve/TUI tests, branch gate, review, ticket close, merge,
  main gate, push and CI track.

## Outcome
