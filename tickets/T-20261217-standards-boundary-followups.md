kind: ticket
status: active
area: tooling
branch: feat/standards-boundary-followups
parent: T-20261217-standards-as-checks
blocked-by:

# Standards boundary follow-ups

## Context

Slice 1 (`T-20261217-standards-boundary-guards`) closed with 43 remaining
`enforceable` registry rules that were inventoried for boundary/invocation
hardening but were not cheaply covered by its static guard. Keep them on an
open ticket so `scripts/standards.sh --report` does not attribute open work to
a done branch and `/audit` can triage them deliberately.

## Acceptance

- [ ] Triage the 43 enforceable boundary rules; wire a deterministic guard or
  test where cheap, otherwise reclassify with a reason and cite the owning
  check.
- [ ] Keep the registry free of rules parked on done tickets
  (`scripts/standards.sh` rejects that shape).
- [ ] Full gate passes and any new guard has a seeded self-test.

## Plan

- Start from `./scripts/standards.sh --report` for this ticket and cluster by
  area; fold small guards into existing scripts/tests rather than adding a new
  parallel checker.

## Outcome
