---
name: fast-lane
description: Use when the user says "fast lane", "fast-lane", or asks for a quick local edit/build that should skip the ticket, branch, review and gate and install the nile binary. Not for normal slices.
---

# Fast lane

Use this skill only when the user names the fast lane (or explicitly asks for
a quick local edit installed immediately). It is the project's local-only
lane: `.worktrees/fast` on branch `fast`, driven by `scripts/fast.sh`.

- Read `docs/fast-lane.md` for the full contract.
- If `.worktrees/fast` is missing or stale, run `scripts/fast.sh --init` from
  the main worktree (it syncs a clean, commit-free fast worktree to `main`).
- Edit in `.worktrees/fast`, then run `scripts/fast.sh --release "message"`
  (or `--debug`). It formats, builds, installs `$CARGO_HOME/bin/nile` + `nle`,
  and commits with a `Fast-Lane: true` trailer.
- Verify `${CARGO_HOME:-$HOME/.cargo}/bin/nile --version`.
- Do **not** create a ticket or branch, run `scripts/check.sh`/clippy/rustdoc,
  run the review subagent, push, tag, or merge.
- Hardening is separate: `scripts/harden.sh` batches the fast commits into a
  `harden/<batch>` branch and runs the full gate; after the PR merges run
  `scripts/harden.sh --reset-fast`.
