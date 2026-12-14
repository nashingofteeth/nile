kind: ticket
status: active      # proposed | active | blocked | review | done | dropped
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
- [ ] AGENTS names the fast-lane trigger phrases and links `docs/fast-lane.md`.
- [ ] `.opencode/commands/fast-lane.md` drives `/fast-lane` end to end.
- [ ] `.opencode/skills/fast-lane/SKILL.md` auto-matches the trigger phrases.
- [ ] `scripts/fast.sh --status` and `--sync` exist; `--init` syncs a clean,
      commit-free fast worktree to `main`; the loop prints the installed
      version and local-only reminder.
- [ ] `docs/fast-lane.md` has an agent contract; `docs/worktrees.md` points to
      it for explicitly requested quick local edits.
- [ ] `scripts/tests/test_fast_lane_contract.py` guards the wording, files and
      `fast.sh --help` surface in the gate.
