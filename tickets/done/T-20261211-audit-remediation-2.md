kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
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
- [x] Every fixed finding has a focused test; the full gate is green.
- [x] Remaining findings are explicitly deferred with a reason in `## Outcome`.
- [x] The audit's duplicate findings are fixed once, not per slice.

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
Merged to `main` as `504be4c8` (`Merge fix/audit-remediation-2: audit
remediation pass 2`); the branch was reviewed and deleted. All six batches
landed, from the
visual-cache commits through the gate/docs batch. Focused tests were added for
every fixed finding. A three-slice read-only review of the branch then found
five further issues (gap-at-blend paste, ripple-paste blend handles, add
preflight saving before the paste, a weak frames refusal test, a weak message
test, a 1×-only blend bound test, the audio-key probe hole, one-shot state-dir
mode) — all fixed in the review follow-up commits. Full gate:
`CHECK_SKIP_INSTALL=1 scripts/check.sh` green, 3398 passed / 0 failed / 0
ignored (default 2755 + headless 643), release build + demo included.

Deferred with reasons (not fixed):
- F11.2/F11.3 (fx form vs timeline at 60×18 and 40×8): at those heights the
  four form fields, the hint sheet and every track row do not fit together.
  The form's info floor winning is already documented in `panels/mod.rs`; the
  AGENTS sentence would need approval to add that exception. A later layout
  slice should decide whether the form scrolls or the timeline clips.
- F03.2 (P at a blend start): the audit's own slice refuted this as intended
  (`EditError::Transition`); no change.
- F15.3 (`FramesArgs` can represent cache-without-clip): the argv path now
  refuses with a typed error and a test; making it a sum type is a cleanup, not
  a behaviour fix.
