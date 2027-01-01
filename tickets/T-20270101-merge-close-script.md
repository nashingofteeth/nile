kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Add a deterministic merge-and-close path for reviewed branches

## Context
The working loop in `AGENTS.md` and the close contract in `tickets/README.md`
require that the reviewed branch is the one that merges (no `fix/...-review`
branch), the ticket closes with an `## Outcome` and moves to `tickets/done/`,
the merge is `--no-ff` with a subject repeating the ticket id, the gate reruns
on `main`, `main` is pushed, branches/worktrees are removed and CI is tracked.
Today all of that is prose an agent can skip or reorder.

## Acceptance
- [ ] `scripts/merge.sh <branch>` (or equivalent) validates a clean tree, a
      `feat/`/`fix/` branch (never `*-review`), and a matching ticket whose
      `branch:` equals `<branch>` and whose `status: done` with `## Outcome`
      lives in `tickets/done/`; it refuses otherwise.
- [ ] It merges with `--no-ff` using a message that repeats the ticket id
      (e.g. `Merge branch 'fix/x' (T-...): ...`), then reruns the gate on
      `main`; a gate failure exits non-zero without pushing.
- [ ] With a push flag (or default, decided in plan) it pushes `main`, removes
      the branch worktree if held, deletes the local branch and reports the
      CI run state; `--no-push` stops before push/cleanup for local review.
- [ ] `scripts/tests/test_merge_contract.py` uses temporary git repos and a
      stubbed gate to cover wrong branch name, `*-review` refusal, dirty tree,
      missing/mismatched ticket, done-ticket placement, `--no-ff` merge subject,
      gate failure, `--no-push`, worktree/branch cleanup and push target.
- [ ] `scripts/shellcheck-targets` includes the script and shellcheck passes;
      `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` and
      `scripts/check.sh --docs` pass.
- [ ] `AGENTS.md` working loop, `tickets/README.md` close step and
      `docs/worktrees.md` point at the script where the flow is mechanical;
      AGENTS change follows the approval rule.

## Plan
- Keep human/reviewer decisions (only merge on request, fix review findings)
  outside the script; automate only validation, merge, gate, push, cleanup
  and CI reporting.
- Discover the branch's ticket by its `branch:` header and require exactly one
  match; allow an explicit ticket id argument only if ambiguous diagnosis is
  needed (refuse on ambiguity by default).
- Use a temporary bare remote in tests to prove push and branch deletion
  behavior; inject the gate command through an env override so tests stay
  fast.

## Outcome
