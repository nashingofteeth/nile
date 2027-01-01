kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Guard ticket-only commits on main

## Context
`AGENTS.md` and `docs/standards.toml` (`AGENTS.04`) now allow only `tickets/`
paths to commit directly on `main`, with everything else on a branch merged
with `--no-ff`. The policy is prose-only: an agent can still commit code or
docs directly on `main`, and the existing `.githooks/pre-push` is advisory and
only covers fast-lane pushes. A guard must allow normal `--no-ff` merges into
`main` while rejecting direct non-ticket commits.

## Acceptance
- [ ] `scripts/main-guard.sh` rejects a direct commit on `main` that changes
      any path outside `tickets/`, and accepts ticket-only direct commits and
      merge commits whose merged branch changes code or docs.
- [ ] `.githooks/pre-commit` refuses staged non-`tickets/` paths when on
      `main` with a message pointing to the branch/worktree flow; hook
      installation stays covered by `git config core.hooksPath .githooks`.
- [ ] CI checks the pushed `main` range for direct non-ticket commits
      (`git rev-list --first-parent` non-merge commits in `before..HEAD`) so a
      pushed bypass fails without local hooks; first push/root edge is handled.
- [ ] `scripts/tests/test_main_guard_contract.py` covers ticket-only commit,
      mixed non-ticket commit, `--no-ff` merge, ticket-only merge, root commit
      and bad range using temporary git repos; passes under
      `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`.
- [ ] `scripts/shellcheck-targets` includes new shell scripts and shellcheck
      passes; `scripts/check.sh --docs` passes.

## Plan
- Implement the guard with `git diff-tree --no-commit-id --name-only -r` for
  direct commits and first-parent non-merge walking for ranges; keep all
  `tickets/` path checks explicit so files elsewhere on `main` fail.
- Add the pre-commit hook and wire the range check into CI/docs workflow
  steps for `main` pushes.
- Self-test the shell guard and cover the same cases in the Python contract
  suite with fixture repos.
- Update `docs/worktrees.md` / `tickets/README.md` only if the hook changes
  the documented flow.

## Outcome
