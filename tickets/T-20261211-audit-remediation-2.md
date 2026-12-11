kind: ticket
status: active      # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch: fix/audit-remediation-2               # required for active/review: feat/... or fix/...
parent:               # optional T-... (the plan this serves)
blocked-by:           # optional T-..., T-...

# <title>

## Context
The fresh audit at `b1808774` (`REVIEW_HOME=~/.local/state/nile/review-post2`)
finished 16/16 slices with 64 findings. The highest-impact groups are the new
visual cache (a `--cache` panic, no prune, several tests that cannot fail), the
all-muted-picture/audible-audio export+master split, blend handle/adjacency and
speed-unit bugs, history/migrate legacy paths, and serve lock/backpressure.
The audit itself made no fixes; this ticket is the remediation pass.

## Acceptance
- [ ] Every fixed finding has a focused test; the full gate is green.
- [ ] Remaining findings are explicitly deferred with a reason in `## Outcome`.
- [ ]

## Plan
Batch 1 — visual cache: refuse cache-without-clip without a panic, prune
`cache/visual`, make the refresh/id/fps/gap/sub-frame tests discriminating, and
fix the analysis.md cache prose.
Batch 2 — export/master/stream: export black+audio when every video track is
muted, keep the continuous audio master, and stop the Play stream baking the
sequence post per window.
Batch 3 — blends/speed: keep the surviving blend handles contiguous on paste,
scale the blend reservation by the rate, pin the `dd` gap-beside-blend case,
and correct the transitions/speed docs.
Batch 4 — history/migrate: reset the adjacent sidecar, canonicalize legacy
paths, make a refused TUI add leave the pool unchanged, refuse transition
source bounds, and fix the raw-batch panic/messages.
Batch 5 — protocol/serve/playhead/parity: lock drop ownership, owner-only
state dir for TUI/MCP, stdio backpressure, percentage-flag parity, and the
playhead test/classification gaps.
Batch 6 — docs/TUI/CI: the remaining README/PLAN/docs drift, prompt/TUI sizing,
and gate-comment/totals/shellcheck duplication.

## Outcome
Pending.
