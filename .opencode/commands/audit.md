---
description: Run or resume the nile audit loop (one read-only subagent per slice)
agent: build
subagent: false
---

Run the nile audit loop: one read-only review slice per subagent, resumable
across sessions and context loss.

Arguments: `$ARGUMENTS`

Parse them as: an optional slice count (`all` when empty), then an optional
queue path (default `scripts/review/queue.md`). Anything else is a usage error —
say so and stop without touching state.

Paths:

- repo: the current project root — **never edit it**
- `REVIEW_HOME="${REVIEW_HOME:-$HOME/.local/state/nile/review}"`
- review tree: `<repo>/.review/worktree`, a git worktree detached at the pin
- pin: the commit saved in `$REVIEW_HOME/pin`

Reach `$REVIEW_HOME` and the review tree's own state with **shell only**
(`cat`, `mkdir -p`, `cat > file`). Do not use the read/write/edit tools outside
the repo: those paths are outside the project and will prompt or be refused.

## 1. Preflight

- Resolve repo, `REVIEW_HOME`, the queue argument, and the pin.
- First run (no `$REVIEW_HOME/state.md`): before writing any state, verify the
  queue file exists and has at least one `### S…` heading; stop otherwise. If
  `$REVIEW_HOME/pin`, `$REVIEW_HOME/queue.md` or `$REVIEW_HOME/log` already
  exists, stop and say the run is half-initialized rather than overwriting it.
  Otherwise: `mkdir -p "$REVIEW_HOME/log"`, copy the queue to
  `$REVIEW_HOME/queue.md` (frozen for this run — later edits to the repo's queue
  do not affect a run in progress), save `git -C <repo> rev-parse HEAD` into
  `$REVIEW_HOME/pin`, copy `scripts/review/state.template.md` to
  `$REVIEW_HOME/state.md`, fill in the pin and the date, and replace the sample
  coverage row with one row per `### S…` heading in the frozen queue, all
  `pending`.
- Resume (`$REVIEW_HOME/state.md` exists): require the frozen `pin`,
  `queue.md` and `state.md` to exist; stop if any is missing. Read the pin from
  `$REVIEW_HOME/pin`; never recompute it on resume.
- Worktree: if `<repo>/.review/worktree` exists, verify its
  `git rev-parse HEAD` equals the pin; if not, stop and say the mismatch.
  Otherwise create it with
  `git -C <repo> worktree add --detach .review/worktree "$(cat "$REVIEW_HOME/pin")"`.
- Stop immediately if `git -C <repo>/.review/worktree status --porcelain` is
  non-empty: the review tree must be pristine.

## 2. Loop

Repeat up to the slice limit (`all` means until no candidate remains):

1. Pick the next incomplete slice: the lowest-numbered slice marked `pending`;
   only when no slice is `pending`, pick the lowest-numbered `partial` slice not
   yet attempted in this invocation. Never attempt the same slice twice in one
   invocation. If none is left, go to step 3.
2. Spawn exactly one subagent with `agent: nile-audit-review` and **no model** —
   it inherits this session's model. Its prompt carries the slice text verbatim,
   the review tree path, the pin, and "return the report as text".
   When it returns (or fails before returning a report):
   - First verify the review tree is still clean and still at the pin. If either
     changed, stop and say which without changing state.
   - If the subagent failed before returning a report, record
     `partial (subagent failed)` in the coverage row and stop.
   - Validate the report's `## S<NN> <slug> @ <pin> (<date>)` header (pin must
     match), its `Status:` line, `Checked clean:`, `Findings:`, `Deferred:` and
     `Friction:` lines. If malformed, stop and say what is missing without
     changing state.
   - Write the report verbatim to `$REVIEW_HOME/log/`. Use `<NN>-<slug>.md` for
     the first attempt; if it exists, use the next unused `<NN>-<slug>-<N>.md`
     (`-2`, `-3`, …). Never overwrite a log.
   - Update `$REVIEW_HOME/state.md`: set the coverage row's `Status` to `done`
     or `partial (...)` and list every report file for that slice in `Report`;
     append each finding whose id is not already in the ledger as
     `- <id> [<severity>] <file>:<line> — <claim> — open`; append each
     `Checked clean` bullet not already in the verified-clean list, prefixed
     with its slice id; append the `Friction` line to `## Friction` unless it is
     `none`.
3. Finish with a table of slice, status and finding count, then the next
   decision. Mention anything left `partial`.

## Rules

- This command produces **findings only**: never fix, edit, commit, merge,
  reset or clean the repo or the review tree.
- The parent writes only `$REVIEW_HOME` state/log files and git worktree
  metadata; subagents verify with shell but do not modify project files.
- Keep your own context small: read `state.md` and the queue, not the code the
  subagents review. Do not re-derive their findings.
- One subagent per slice, one slice at a time — no parallel slices, or two
  children will race the same state file.
- If the user asks to stop, stop after the current subagent returns and leave
  `state.md` accurate.
