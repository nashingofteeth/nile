kind: todo
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Per-track sync lock

## Context
`PLAN.md`'s open decision: the first video track is always the master, so an
overlay/audio track cannot opt out of its ripple. Add the opt-out without
weakening the master rule.

## Acceptance
- [ ] A track flag is serialized and clamped; ripple follows it; a behaviour
  test covers opt-out and the default.
