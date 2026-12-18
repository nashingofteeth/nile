kind: ticket
status: active
area: tooling
branch: feat/agent-feedback
parent:
blocked-by:

# Agent friction feedback loop

## Context

Agents are half the target userbase for nile (human/agent co-operative video
editing). Agents routinely notice confusing CLI behaviour, unclear errors/docs,
awkward codebase APIs or dev-environment friction, then work around it silently.
Capture that feedback so nile and its development workflow improve from actual
agent usage without blocking the task at hand.

## Acceptance

- [ ] `AGENTS.md` carries a short imperative rule asking agents to report
  concrete friction encountered while using nile or working in the repo
  (confusing command/error/help, missing or stale doc, awkward API/guard,
  repeated workaround) in the slice report and to file a ticket when actionable
  or repeated. (User approved adding this AGENTS rule.)
- [ ] A deterministic location/format is documented for agent feedback (at
  least a `Friction:` line in the slice report plus `tickets/` for actionable
  items); no scattered state files outside the repo.
- [ ] A lightweight guard/test keeps the AGENTS instruction present and
  `AGENTS.md` within its existing line budget by pruning/condensing an
  equivalent sentence rather than raising the ceiling.
- [ ] Docs (`docs/worktrees.md` or `docs/review-loop.md`) point to the loop so
  agents know where feedback goes; full gate passes.

## Plan

- Add the rule with the user-requested wording after the existing Slices 1–3
  land; keep it <=3 lines and budget-neutral by editing an existing rule.
- Default mechanism: end-of-slice/summary `Friction:` bullet(s) naming tool or
  repo friction; file a normal ticket when it is a real improvement or repeats.
  Keep it non-blocking for the current task.
- Add a small `scripts/tests` contract test (like the fast-lane contract test)
  that asserts the rule and pointer exist; update docs with the exact format.

## Outcome
