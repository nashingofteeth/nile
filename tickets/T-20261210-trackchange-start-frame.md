kind: todo
status: active
area: protocol
branch: refactor/history-v30
parent:
blocked-by:

# Remove or use `TrackChange.start_frame`

## Context
`PLAN.md` lists the field as serialized but unused. A later protocol/state
cleanup either consumes it or removes it with a format bump.

## Acceptance
- [ ] Consumed with a test, or removed behind the next project/history bump;
  `PLAN.md` drops the bullet.
