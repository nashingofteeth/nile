kind: ticket
status: done
area: tooling
branch: feat/ticket-shape-checks
parent:
blocked-by:

# Tighten ticket shape checks in tickets.sh

## Context
`tickets/README.md` requires an `Acceptance` section with the test or argv that
proves a ticket, a `Plan` for plans, an `Outcome` for closed items, and a valid
`branch:` for active/review tickets. `scripts/tickets.sh check` currently only
checks that the required headings exist: an empty heading or empty Outcome
passes, `branch:` accepts any non-empty value, and two active tickets can
claim the same branch.

## Acceptance
- [x] `scripts/tickets.sh check` rejects a `kind: ticket` with no non-empty
      checkbox item under `## Acceptance`, and a `plan` with an empty
      `## Plan`.
- [ ] `done`/`dropped` tickets with an empty `## Outcome` are rejected.
- [ ] `branch:` on active/review tickets must match `feat/...` or `fix/...`
      with a valid slug, and the same branch cannot be claimed by more than
      one active/review ticket; when run inside a git worktree, an active
      ticket whose `branch:` differs from the checked-out branch is rejected
      (integration/main checkouts are exempt as documented).
- [ ] `scripts/tickets.sh --self-test` fixtures cover each new refusal
      (empty Acceptance, empty Plan, empty Outcome, bad branch format,
      duplicate branch claim, current-branch mismatch with an exempt main
      checkout) and keeps the existing valid fixtures passing.
- [ ] `scripts/tickets.sh check` passes on the current ticket tree and the
      `scripts/check.sh --docs` gate passes.

## Plan
- Extend the existing bash pass-2/pass-3 checks with section-content helpers
  (non-comment body line and `- [ ]`/`- [x]` detection) and keep error
  messages file:line oriented.
- Build branch claims from active/review headers in pass 2, validate format
  there and uniqueness in pass 3; use `git rev-parse --abbrev-ref HEAD` only
  when inside a git worktree and skip on detached/main.
- Add self-test fixtures alongside the existing ones; update
  `tickets/README.md` only if a rule needs spelling out for the new checks.

## Outcome

Closed on `feat/ticket-shape-checks` (`798a819a`): `scripts/tickets.sh`
now rejects an empty Acceptance item, empty `Plan` text, empty `Outcome` text,
malformed active/review branch names and duplicate branch claims, and refuses
unclaimed feature/fix checkouts while exempting integration/main/detached
checkouts. Fixed the seven done tickets whose acceptance bullets lacked
checkboxes and documented the rules in `tickets/README.md`.

Gate: `scripts/check.sh --docs` passed; local shellcheck skipped (CI runs it).

Review fixes: removed an unused local (ShellCheck), made the section scanners
fence-aware so fenced code cannot end a section or fake a checkbox, limited
checkout claims to active/review or done/dropped branches, and added self-test
fixtures for fenced Acceptance blocks, proposed-only branches and an unclaimed
branch with no active claims. Shellcheck (v0.10.0) is clean on
`scripts/tickets.sh`; `scripts/tickets.sh --self-test` and `check` pass and
`scripts/check.sh --docs` was rerun after the fix.

Deviations/residual risk: parallel active claims are allowed when the
checked-out branch is claimed by any ticket header (so parallel worktrees keep
working); an unclaimed feature/fix checkout reports active claims whose branch
differs. Section content helpers ignore blank/comment lines and union repeated
`## Outcome` headings, so legacy done tickets with an empty heading plus a
filled duplicate stay green.
