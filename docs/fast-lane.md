# Fast lane: local iteration, hardened before push

Read before using the `fast` branch or changing `scripts/fast.sh`,
`scripts/harden.sh` or `.githooks/pre-push`.

- **Agent contract.** If the user says **"fast lane"**, **"fast-lane"** or
  **"quick local"** (or asks for a local edit that installs the binary now),
  use this lane instead of the normal ticket → branch → review → gate flow:
  run `scripts/fast.sh --init` from main if the fast worktree is missing or
  stale, edit in `.worktrees/fast`, run
  `scripts/fast.sh "message"`, verify
  `${CARGO_HOME:-$HOME/.cargo}/bin/nile --version`, and report the commit and
  installed version. Do **not** create a ticket/branch, run
  `scripts/check.sh`/clippy/rustdoc, run review, push, tag or merge.
  `/fast-lane` loads the same contract; `scripts/fast.sh --status` shows the
  base/ahead/behind/installed version.
- **Two lanes, one validated history.** `fast` is a long-lived **local**
  branch for quick clip/Jev edits; it is built and installed but never pushed.
  `main` stays the validated line: the only way into it is a `harden/<batch>`
  branch that passed the full `scripts/check.sh` and CI.
- **Setup (once).** From `main`:

  ```sh
  scripts/fast.sh --init
  ```

  This creates `.worktrees/fast` on the fast branch, syncs a clean
  commit-free fast worktree to `main`, and enables the advisory pre-push hook
  (`git config core.hooksPath .githooks`). `scripts/fast.sh --status` shows
  the base, ahead/behind counts and the installed binary; `--sync` resets a
  clean fast worktree with no local commits back to `main`.
- **The loop.** Work in `.worktrees/fast`:

  ```sh
  cd .worktrees/fast
  # edit
  scripts/fast.sh "wip: tighter Jev threshold"
  ```

  The script formats (`cargo fmt --all`), builds, installs and commits.
  Defaults: **release** build + install `nile` and the `nle` symlink into
  `$CARGO_HOME/bin` (usually `~/.cargo/bin`). Use `--debug` for the fastest
  loop or `--no-install` to only build. Every fast commit carries a
  `Fast-Lane: true` trailer and is local-only; the script never pushes.
- **What is skipped.** No `scripts/check.sh`, no CI, no clippy/rustdoc/tests;
  only the compile, the install and the commit. That is deliberate: failures
  are expected to be fixed in the harden batch.
- **Harden before any push.** From the main worktree:

  ```sh
  scripts/harden.sh                  # batch name = timestamp
  scripts/harden.sh --batch jev-1    # named batch
  ```

  It requires `main` to equal `origin/main`, a clean fast worktree and at
  least one fast commit. It creates `.worktrees/harden-<batch>` from
  `origin/main`, merges `fast` with `--no-ff` (the fast commits are preserved,
  not squashed), and runs the full `scripts/check.sh`. A conflict or a failed
  gate leaves the worktree in place for fixes; rerun the gate there.
- **Push and merge.** On success the script prints the push/PR commands (or
  run `scripts/harden.sh --push`). Push `harden/<batch>`, open the PR and let
  CI run; merge with `--no-ff` after the new gate and CI are green. Put
  `Validated-Fast-Tip: <sha>` in the PR/merge message. `main` is the release
  branch; do not tag or publish from the fast lane.
- **Reset after the merge.**

  ```sh
  scripts/harden.sh --reset-fast
  git worktree remove .worktrees/harden-<batch>
  ```

  The fast branch moves to the new `main`; the validated commits remain in
  `main`. The next batch starts clean.
- **Audit what is unvalidated.** `git log --grep='Fast-Lane: true' main..fast`
  lists the current batch. After `--reset-fast` the range is empty.
- **The pre-push hook only warns.** If fast has commits not in `main` and a
  push is not a `harden/*` branch, the hook prints a warning on stderr and
  lets the push continue. It never blocks; `--no-verify` is unnecessary.
  Enable it with `git config core.hooksPath .githooks` if `--init` was not used.
- **Rules.** Never push `fast`; never merge a fast commit without a harden
  batch; keep the fast worktree committed before hardening. The lane is local,
  so worktrees other than `fast` can keep using the normal one-slice flow.
