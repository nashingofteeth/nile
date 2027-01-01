kind: ticket
status: active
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
- [ ] `scripts/tickets.sh check` rejects a `kind: ticket` with no non-empty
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
