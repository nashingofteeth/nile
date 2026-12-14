---
description: Run the local fast lane (edit in .worktrees/fast, install, commit; no gate)
agent: build
subagent: false
---

Run a change through nile's **local fast lane**, not the normal slice flow.

Arguments: `$ARGUMENTS`

## Steps

1. If `.worktrees/fast` does not exist or is stale, from the main worktree run
   `scripts/fast.sh --init` (it creates/syncs a clean, commit-free fast
   worktree to `main`), then `scripts/fast.sh --status`.
2. Work only in `.worktrees/fast` on branch `fast`. Do not create a ticket, a
   `feat/*`/`fix/*` branch, or a worktree for this change; do not run
   `scripts/check.sh`, clippy, rustdoc, or the review subagent.
3. Make the requested change. Keep it compiling; run a focused `cargo test`
   only if it is cheap and settles the change. (`scripts/fast.sh` formats
   automatically.)
4. From `.worktrees/fast`, run `scripts/fast.sh --release "message"` (or
   `--debug` for the fastest loop). It formats, builds, installs
   `$CARGO_HOME/bin/nile` + the `nle` symlink, and commits with a
   `Fast-Lane: true` trailer.
5. Verify the installed binary: `nile --version` (or
   `${CARGO_HOME:-$HOME/.cargo}/bin/nile --version`). Report the commit, the
   installed version, and what changed.

## Hard rules
- Never push `fast`. Never run `git push` from the fast worktree.
- The fast lane is local-only and unvalidated; do not tag, publish, or merge.
- Hardening is a separate request: `scripts/harden.sh` merges the fast batch
  into `harden/<batch>`, runs the full gate, and after the PR merges run
  `scripts/harden.sh --reset-fast`. Read `docs/fast-lane.md` for the contract.
