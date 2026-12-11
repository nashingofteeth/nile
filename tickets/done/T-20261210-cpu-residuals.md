kind: todo
status: done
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
- [x] Each residual has a decision line with the measured reason; any change
  keeps the default path green.

## Outcome
All four residuals are settled in `docs/pitfalls/render-report.md`:
keep the 2–3 split-agent cap, do not pin x264 threads, keep marker/content
completeness instead of a manifest, and keep the 500 ms jobs poll. No code
path or default single-worker export changed.
