kind: ticket
status: done
area: tooling
branch: feat/clip-selection-tightening
parent:
blocked-by:

# Tighten clip selection lead-ins and optional internal pauses

## Context

The Amaranth first-draft review flagged selection windows that open on
conversational filler/reaction sentences before the actual instruction (for
example clip_01 opens on "This is great to learn how to fringe. It is. So
we're going to take our strip…") and clips whose contiguous window carries a
long internal pause even though the miner was told never to span a marked
silence. The prompt asked for clear openings but normalization never removed
reaction lead-ins, and there was no opt-in way to splice out a long internal
pause as a composite.

## Acceptance

- [ ] `clipgen select` drops leading filler/reaction sentences before the
  first substantive instruction sentence during finalization, with unit tests
  for reaction chains, instruction openings and all-lead-in windows; the
  miner prompt explicitly rejects filler/reaction lead-ins.
- [ ] `--drop-pauses` (opt-in, conflicts with `--no-composite`) splits
  selected windows at internal pauses of at least 1.5 s into composite
  moments, keeping outer padding and skipping splits that would leave a
  piece under four seconds; unit and CLI tests pin split/no-split cases and
  the selection constraint round-trip.
- [ ] Rules are documented in `docs/experts/clip.md`; focused tests and full
  `scripts/check.sh` pass.

## Plan

1. Add a transcript helper that walks `sentences_from_words` and recognizes
   conservative reaction/filler opening sentences while keeping a substantive
   instruction sentence as the new start.
2. Apply lead-in trimming in `finalize` after outer padding (so the padding
   guard cannot re-expand into a dropped sentence) and expose the prompt rule.
3. Add `drop_pauses` to selection `Constraints` (skipped when false for
   serialization compatibility), CLI flag `--drop-pauses` on `select`, and a
   finalize pass that turns long internal gaps into composite moments around
   word groups while preserving outer padding.
4. Update docs, run focused tests and the full gate, then review and merge.

## Outcome

Closed on `feat/clip-selection-tightening` (commits `a83b1965`, `e3dc7df7`, the close and
review hardening `9d3d0476`):

- `e3dc7df7`: `finalize` trims padded starts past leading conservative
  filler/reaction sentences (`trim_lead_in`) to the first substantive
  sentence, and the miner prompt explicitly rejects filler/reaction lead-ins.
  `--drop-pauses` (recorded as an optional constraint, refused with
  `--no-composite`) splits internal >=1.5 s pauses into composite moments
  around word groups, keeps outer padding, and skips splits leaving a piece
  under 4 s. Docs and skill describe the behavior; tests cover transcript
  classification, finalization, constraint serialization and the CLI flow.
- Focused `cargo test -p clip-expert` and clippy `--all-targets -D warnings`
  passed. Full `CHECK_SKIP_INSTALL=1 scripts/check.sh` exit 0:
  **4,306 passed, 0 failed** (167 test binaries), budgets/standards/boundaries
  green.
- Review hardening: evaluative reactions require the evaluative word at the
  predicate head (so "This is a good time to fold the strip." stays), and
  normalized candidates are trimmed/split before `review_candidates` so the
  reviewer never sees reaction lead-ins or dead air `--drop-pauses` removes.
- Not done: live Amaranth re-mining; the actual Amaranth project remains
  untouched at v30.
