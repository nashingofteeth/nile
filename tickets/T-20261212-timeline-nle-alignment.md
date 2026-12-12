kind: ticket
status: active        # proposed | active | blocked | review | done | dropped
area: tooling
branch: fix/timeline-nle-alignment

# Adversarial timeline construction against NLE expectations

## Context

The timeline model and the action catalog have grown around specific rules
(base video track is the master sequence, gaps are ordinary segments, trims
consume the segment on their side, transitions borrow handles). Those rules
are documented, but they have not been swept as a set against what established
NLEs (Premiere Pro, Resolve, Final Cut Pro) do for ordinary trim, ripple,
insert/overwrite, slip/slide/roll, gap, transition, speed and multi-track
operations.

This ticket is the read-only probe and the refinement pass. The probe phase
uses parallel subagents on throw-away projects to construct adversarial
timelines and execute actions, then records every mismatch with an exact argv,
pre/post state, the expected NLE behaviour and a severity. Production code
changes only after the findings are consolidated.

## Acceptance

- [ ] Four probe reports cover: trim/extend/gaps; insert/overwrite/paste/
      delete/ranges; transitions/speed/effects; multi-track/undo/playhead.
- [ ] Every mismatch has an exact reproducible argv, pre/post `show --json`
      state, the expected Premiere/Resolve/FCP behaviour, and a severity.
- [ ] Model-specific choices (base-track master sync, no linked A/V pairs,
      transitions as opaque segments) are classified as intentional, a missing
      feature, or a bug — not silently treated as defects.
- [ ] The consolidation names the refinements worth doing, each with a test
      shape; no production code changes in the probe phase.
- [ ] `PLAN.md`/`docs/pitfalls/*` links are updated only for the rules the
      refinement changes.

## Plan

1. Dispatch four read-only probe agents, each using a private
   `/tmp/opencode/timeline-probe-*` project and the main checkout's
   `target/debug/nile`; they must not edit the repo.
2. Each agent runs its scenario matrix, compares the observed model to the NLE
   convention, and returns a compact table (argv, expected, observed, severity,
   intentional-or-bug).
3. Consolidate the findings here, choose the refinements, and implement them
   on this branch with focused `behaviour_*`/`hostile_*` tests.
4. Run the integration full gate once, update docs/ticket Outcome, merge.

## Outcome
