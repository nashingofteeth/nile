kind: ticket
status: done
area: tooling
branch: fix/audit-2
parent:
blocked-by:

# Land the post-remediation audit fixes

## Context
The second audit (`REVIEW_HOME=~/.local/state/nile/review-post`, pinned at
`c6424b3b`) re-checked the areas touched by batches A–E and found new bugs in
the CLI undo anchor, rate-less clamping, migrate validation, paste/extend
boundaries, speed crop keys, the session-lock liveness probe, still/proxy keys,
the muted audio master, the history sidecar layout and the fx-form layout. The
branch fixes the non-AGENTS findings in reviewable commits; the user has asked
that it not be merged until they say so.

## Acceptance
- [x] `CHECK_SKIP_INSTALL=1 scripts/check.sh` is green on the branch tip
  (`3348 passed, 0 failed`).
- [x] `scripts/tickets.sh check` is green.
- [x] The fixed findings are recorded in the audit ledger; the AGENTS-only
  wording (F01.4/F07.3/F11.3) is approved and included.
- [x] Merge only on the user's instruction; move this file to `tickets/done/`
  with the commit range in `## Outcome`.

## Plan
Fix in slices: CLI/app playhead anchors; checked core time and source bounds;
migrate/history safety; paste and extend blend/speed bounds; proxy/still and
audio-master keys; serve transport/lock liveness; TUI form sizing. Each slice
gets a focused test and keeps the 1×/SPFS byte-identical paths unchanged.

## Outcome
Landed in `973a6d5b..40e5d593` (34 commits). `fix/audit-2` fixes the non-AGENTS findings
from the second audit: CLI undo anchors, rate-less clamping, migrate/history
safety, paste/extend blend and speed bounds, speed crop keys, source-bound
load/save checks, session-lock liveness, proxy/still keys, the muted audio
master, serve transport/job docs, TUI form sizing, playhead docs, id-hole and
audio-only dump coverage, and README/PLAN drift. Also includes the approved
AGENTS wording (pool recorder/restorer, new-action `SPECS`/`Cmd`/sample, and
`panel_heights_with_info`). Full gate at `40e5d593`: `3348 passed, 0 failed`;
claim branch `docs/claim-audit-remediation` carries the active intake.
