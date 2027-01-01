kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Extract a deterministic audit-loop state helper

## Context
`.opencode/commands/audit.md` implements the resumable audit loop as prose for
the model to execute over shell: queue freeze and pin capture, pristine and
pinned worktree verification before/after each slice, report header
validation, unique retry naming, `state.md` coverage/ledger/verified-clean/
friction updates and sequential execution. Any drift can overwrite logs,
append duplicates or run against a changed review tree. `scripts/review/`
currently holds only `queue.md` and `state.template.md`.

## Acceptance
- [ ] A helper (e.g. `scripts/review/audit_state.py`) provides deterministic
      subcommands for init/preflight, verify-tree, next-slice/attempt
      selection, and record-report; `.opencode/commands/audit.md` invokes it
      instead of describing the state arithmetic in prose.
- [ ] Init refuses half-initialized state and bad queues, freezes queue/pin/
      state, and generates one `pending` coverage row per `### S...` heading;
      resume never recomputes the pin.
- [ ] Verify-tree rejects a wrong pin or dirty review tree; record-report
      validates the required header/status/sections and pin, writes the next
      unused `NN-slug[-N].md` without overwriting, and idempotently appends
      new findings, verified-clean entries and friction to `state.md`.
- [ ] Concurrent runs against the same `REVIEW_HOME` are refused by a lock so
      one slice runs at a time.
- [ ] `scripts/tests/test_audit_state.py` uses temporary `REVIEW_HOME` repos
      with no model/network calls to cover first init, resume, malformed queue,
      dirty/mismatched pinned worktree, retry suffixing, duplicate ledger ids,
      malformed report, friction/verified-clean updates, and lock contention.
- [ ] `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`,
      `scripts/check.sh --docs`, and shellcheck (if a shell wrapper is added)
      pass; `docs/review-loop.md` matches any command changes.

## Plan
- Put the state machine in one stdlib Python module/CLI with explicit exit
  codes and deterministic stdout markers; the command prompt keeps only
  argument parsing and subagent spawning.
- Use a lock file under `REVIEW_HOME` for the sequential guarantee and atomic
  temp-file-plus-rename writes for `state.md`.
- Test against temporary git repositories and state directories, keeping the
  existing `state.template.md` contract and log naming format.

## Outcome
