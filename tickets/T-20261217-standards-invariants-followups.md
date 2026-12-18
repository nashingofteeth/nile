kind: ticket
status: active
area: tooling
branch: feat/standards-invariants-followups
parent: T-20261217-standards-as-checks
blocked-by:

# Standards invariant follow-ups

## Context

Slice 2 (`T-20261217-standards-invariants`) landed the executable invariant
verifier, seeded property tests and nine promoted rules. The remaining
enforceable rules inventoried for this slice still need deliberate guards or
tests; keep them on an open ticket so `scripts/standards.sh --report` does not
attribute open work to a done branch.

## Acceptance

- [ ] Triage the remaining enforceable invariant rules; add a deterministic
  invariant/test where cheap, otherwise reclassify with a reason and cite the
  owning check.
- [ ] Keep the registry free of open rules parked on done tickets.
- [ ] Full gate passes and any new guard has a seeded self-test.

## Plan

- Start from `./scripts/standards.sh --report` for this ticket; cluster by
  area and fold small checks into the verifier or existing behaviour tests.

## Outcome
