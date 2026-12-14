kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch: feat/fast-lane-contract
parent:
blocked-by:

# Make the fast lane discoverable to agents

## Context
The fast lane (`scripts/fast.sh` -> local `fast` branch, `scripts/harden.sh`
-> `harden/*` + full gate) was documented only in `docs/fast-lane.md` and one
README line. An agent asked to use "fast lane" instead opened a ticket, a
`feat/*` branch and ran the normal review/gate flow. `.worktrees/fast` was
also stale behind `main` with no status/sync command.

## Acceptance
- [x] AGENTS names the fast-lane trigger phrases and links `docs/fast-lane.md`.
- [x] `.opencode/commands/fast-lane.md` drives `/fast-lane` end to end.
- [x] `.opencode/skills/fast-lane/SKILL.md` auto-matches the trigger phrases.
- [x] `scripts/fast.sh --status` and `--sync` exist; `--init` syncs a clean,
      commit-free fast worktree to `main`; the loop prints the installed
      version and local-only reminder.
- [x] `docs/fast-lane.md` has an agent contract; `docs/worktrees.md` points to
      it for explicitly requested quick local edits.
- [x] `scripts/tests/test_fast_lane_contract.py` guards the wording, files and
      `fast.sh --help` surface in the gate.

## Outcome
Merged to `main` as `d4cf6d01` (`Merge feat/fast-lane-contract: codify the
local fast lane for agents`); the branch/worktree were removed. Full gate on
`main`: 3651 passed / 0 failed (default 2946 + headless 705), release + demo.

- AGENTS names the fast-lane trigger phrases and links `docs/fast-lane.md`.
- `/fast-lane` command and the `fast-lane` skill load the same contract; the
  skill now appears in agents' available skills.
- `scripts/fast.sh` has `--status`/`--sync`, a safe `--init` that syncs a
  clean commit-free fast worktree to main, and prints the installed version.
- `scripts/tests/test_fast_lane_contract.py` guards docs/help and exercises
  `--init`/`--status`/`--sync` safety in scratch repos.
