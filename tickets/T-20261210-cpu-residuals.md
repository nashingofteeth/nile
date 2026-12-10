kind: todo
status: proposed
area: render-report
branch:
parent:
blocked-by:

# CPU residuals: agent cap, x264 threads, cache manifest, lock window

## Context
The note records four audit residuals: split agents capped at 2–3
(`docs/worktrees.md`), x264 `-threads 2`, a `.complete` cache manifest, and a
500 ms lock window. Each is a separate decision; do not change the default
single-worker or the byte-identical simple export as a side effect.

## Acceptance
- [ ] Each residual has a decision line with the measured reason; any change
  keeps the default path green.
