kind: todo
status: active
area: sequences
branch: refactor/track-sync-lock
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
