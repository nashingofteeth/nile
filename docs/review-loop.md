# The audit loop (`/audit`)

A long, resumable audit of the codebase, driven through `/audit` rather than a
shell script. One slice at a time, each in a fresh read-only subagent, with
state on disk so a lost context or an overnight pause costs nothing.

## Run it

| Command | What it does |
|---|---|
| `/audit` | run every pending slice from the default queue |
| `/audit 3` | run at most three slices, then stop |
| `/audit all scripts/review/queue.md` | run all of an explicit queue |

A first run freezes the queue and the baseline commit:

```
~/.local/state/nile/review/
  queue.md      the queue as it was when the run started
  state.md      coverage table, findings ledger, verified-clean list, friction
  log/          one report per attempt (00-baseline.md, …)
  pin           the commit the review tree is detached at

.review/worktree/   a git worktree of the repo, detached at the pin
                    (gitignored; recreated from the pin if removed)
```

`state.md` starts from `scripts/review/state.template.md`. The state is written
through the shell, so it can sit outside the tree while the worktree stays
inside it — that keeps the review paths inside the project, where the read tools
can reach them without an approval prompt. Export `REVIEW_HOME` before starting
the session to put the state elsewhere.

`/audit` switches the session to `build`, because only a primary agent can
spawn the reviewers. Do not name a project command after a built-in (`init`,
`review`, `goal`): a project command silently replaces it. Resume by running
`/audit` again: `state.md` is the memory, not the model's context. Inspect
progress with `cat ~/.local/state/nile/review/state.md`; stop the run by
interrupting the session (state stays accurate for the next run). Reports are
append-only; retries get `-2`, `-3`, … suffixes and the coverage table lists
every attempt. Each invocation attempts an incomplete slice at most once.

## What it guards

- **Pinned baseline.** Audit subagents review a worktree detached at the commit
  the run started from, never your working tree. Every report cites that commit.
- **Read-only.** `nile-audit-review` and `nile-review` deny edit/write tools and
  subagents; shell is for verification only. The parent verifies the review tree
  is clean and at the pin before/after a slice and stops if either changed.
- **Sequential.** One slice at a time, so two children cannot race `state.md`.
- **Findings only.** The loop never fixes, commits, merges or cleans. Fixes are
  a separate, explicit pass on their own branch, as `AGENTS.md` requires.

## Reviewer roles

`nile-audit-review` (`.opencode/agents/nile-audit-review.md`) is spawned by
`/audit` for one pinned slice (slice text, review tree path and pin).
`nile-review` (`.opencode/agents/nile-review.md`) is the pre-merge branch
reviewer for a ticket/scope, branch name, worktree, base..head and packet.

Both are read-only, findings-only, and end with a `Friction:` line for concrete
friction; file a `tickets/` item when actionable or repeated (AGENTS.md "Working loop").
`nile-review` uses the implementation packet (base and head SHA, gate totals,
decisions, residual risks, public API or serialized-shape changes) and runs
targeted repros instead of re-running the full gate.

## Models

The files name no model; reviewers inherit the session model, picked per session.

## The queue

`scripts/review/queue.md` is the default: audit areas from the gate and model
invariants through boundaries, TUI, coverage, docs, panics and the newer text,
import, keyed-effect, expert, job and standards surfaces. Each slice names the
`docs/pitfalls/` note to read and its "Done when" line.

Refresh the queue after a milestone and start a new `REVIEW_HOME` so the frozen
copy is the new one. Contracts: `.opencode/agents/nile-audit-review.md` and
`.opencode/agents/nile-review.md`; orchestration: `.opencode/commands/audit.md`.
