kind: ticket
status: done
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

- [x] `:intent` renders the selected proposal's preview evidence: structured
      diff, playhead/anchor consequence, expectation verdicts
      (`pass`/`fail`/`unverifiable`), and bounded stills/contact-sheet/audio/
      report refs. Preview stays read-only and refreshes on selection/reload.
- [x] `enter` accepts the selected reviewable intent through the shared
      `Session::apply_intent` CAS/one-undo path, refreshes the TUI project,
      playhead, monitor/caches and intent list, and reports applied/no-op or
      warnings; `a` approve, `s` skip and `x` reject/note stay local store
      operations only.
- [x] Reject enters a reason composer and stores the reason; `n` edits a human
      review note persisted on the intent (`review_note`, additive serde field
      and `intent.annotate`/session path) and shown in the panel.
- [x] A stale proposal's preview and accept refusal name the revision conflict
      (`intent #id`, built-on/live revisions) without mutating the project;
      remote conflicts preserve the typed expected/actual data.
- [x] Proposals sharing a base revision are listed as alternates and
      `tab`/`shift-tab` cycles through them for comparison.
- [x] Tests cover evidence rendering, apply + undo, composer note/reject,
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

## Outcome

Stage 1 landed: `:intent` is now a review queue. The selected proposal caches
its Stage 0 preview evidence and renders the structured diff, playhead/anchor
consequence, expectation verdicts, bounded stills/sheet/audio/report refs and
preview clamp warnings; preview stays read-only and refreshes on selection,
reload, notes and actions. Enter accepts through the shared
`Session::apply_intent` CAS/one-undo path, refreshes the project, playhead,
monitor/caches and lists, reports clamp/store warnings, and auto-advances past
decided rows. `a` approves, `s` skips, `x` rejects with a reason composer, `n`
edits a persistent human `review_note`, and Tab/Shift-Tab cycles proposals
sharing a base revision (listed as alternates). Stale previews/accepts name
the conflict (server `-32001`, direct/remote built-on/live wording); remote
CAS errors keep expected/actual data.

Commits: `d126da6a` (review_note/annotate core/protocol/serve/session/parity),
`2e6fa962` (TUI review queue + tests), `86c7e18f` (docs), `47e58233` (review
fixes F01.1–F01.7), `8eefa8d7` (F02.1 note on rejected rows).

Gate: branch `4644 passed, 0 failed, 0 ignored` (3708 default + 936 headless),
all budgets/standards/docs/clippy/rustdoc/release/demo green; local shellcheck
skipped (CI runs it). Review clean after `8eefa8d7`. Not done/deferred: actual
still/contact-sheet pixel rendering and `EvidenceDiff`/`ProjectDiff` unification
remain later stages; F01.5 remote-conflict dedup is code-inspected only. Next
decision: Stage 2 perception and expectation catalog.
