kind: todo
status: done
area: tooling
branch:
parent:
blocked-by:

# Refine `nile-review` against other review agents

## Context
The note asks to compare `.opencode/agents/nile-review.md` with OpenCode's
review flow (and other review agents) and close the gaps that matter.

## Acceptance
- [x] A comparison of the contracts, then either the accepted changes or a
  decision to keep the current reviewer.

## Outcome
Compared with the edit-capable review flow and kept `nile-review` read-only:
the audit reviewer must not change the tree it judges. The distinction is now
recorded in `docs/review-loop.md`; the fix pass stays a separate branch with
the full gate.
