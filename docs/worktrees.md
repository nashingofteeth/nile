# Worktrees

Use a worktree when two things need the repo at once: a review against a
pinned commit, a fix branch while `main` stays usable, or a long build beside
another task. One worktree per branch; `main` stays checked out in the main
checkout.

## Layout

| Tree | Job |
|---|---|
| `.worktrees/<branch>` | Feature/fix work. Slashes become dashes: `.worktrees/feat-crop` for `feat/crop`. Gitignored, own `target/`. |
| `.review/worktree` | Audit-owned, detached at the pinned commit. Read-only; never a feature branch. |
| `/tmp/opencode/…` | Disposable transcripts/artifacts only. Do not keep a full build there: `/tmp` cannot hold two targets. |

```sh
git worktree add .worktrees/feat-crop -b feat/crop main
git worktree add .worktrees/fix-x fix/x          # existing branch
git worktree add --detach .worktrees/review 48deaa6
git worktree list
git worktree remove .worktrees/feat-crop         # clean tree only
git worktree prune
```

A branch can only be checked out in one worktree; do not try to `switch` it in
`main` while the worktree holds it. Move the session there when it becomes the
working directory (`session_move`), or pass absolute paths.

## Slice flow

Plan one slice, branch it in a worktree, commit reviewable steps, run the
worktree gate, then a `nile-review` pass (read-only subagent) before merging.
When the user explicitly asks for the **fast lane** (quick local edit +
installed binary), use `.worktrees/fast`/`scripts/fast.sh` instead
(`docs/fast-lane.md`); everything else stays on this branch flow.
Fix findings on the same branch. Independent slices may run as parallel
subagents, one worktree per agent, within the machine-relative cap below;
a docs/decision-only ticket belongs to the integrator, not a worktree. Merge
only with explicit approval.

Before branching parallel slices, check whether one changes a serialized
shape or `PROJECT_VERSION`/`HISTORY_VERSION`. Merge that bump and its version
history to `main` first (via its own branch); otherwise a sibling branch
writes the old number and the merge needs a rebase-time edit.

Parallel slices edit only their own `docs/pitfalls/<area>.md` and their own
`tickets/<id>.md` (`tickets/README.md` is the claim/close contract), and claim
it in a ticket-only intake commit on `main` before dispatch. `PLAN.md`,
`README.md` and the shared version histories are updated once by the
integrator after the batch, so two branches cannot conflict on wording.

An implementation agent hands back a review packet: base and head SHA, the
gate's `test totals` line, decisions and residual risks, and any public API or
serialized-shape change. A `nile-review` agent reads that packet and runs
targeted repros; it does not re-run the full gate or workspace-wide
clippy/tests the implementation already ran. The integrator re-reads only the
model/serialization diff.

Never let an interactive git command wait for an editor in an agent shell.
`git rebase --continue`, `git commit --amend` and `git cherry-pick -e` can
open `$EDITOR`; prefix them with `GIT_EDITOR=true GIT_SEQUENCE_EDITOR=true`
(or `git -c core.editor=true …`). A bare `rebase --continue` hangs until the
command timeout.

## Builds and gates

- Each worktree uses its own `target/` (Cargo's default). **Never share
  `CARGO_TARGET_DIR`** between concurrent worktrees: the shared lock serializes
  builds and a stale artifact has already produced a spurious test failure.
- Fixture **media** is shared across worktrees: `$NILE_FIXTURE_MEDIA_CACHE`,
  else `$XDG_CACHE_HOME/nile/fixtures-media`, else
  `$HOME/.cache/nile/fixtures-media` (a `CARGO_TARGET_TMPDIR` fallback exists
  for tests). The key is the recipe plus the ffmpeg/ffprobe versions *and*
  their `-buildconf` hashes; a `<key>.lock` single-flight means the first cold
  build wins and the rest wait, then reuse `<key>.complete`. **Never edit a
  cache in place** — delete the key or point `NILE_FIXTURE_MEDIA_CACHE` at a
  private root to rebuild.
- Fixture **templates** (`base_sequence.json`, `base_hostile.json`) stay
  per-worktree under `$CARGO_TARGET_TMPDIR/nle-fixtures/<key>`, keyed by the
  media key, the project/history formats, the shared media path, the `nile`
  binary stamp and the `template.rs` recipe hash.
- Per-slice loop: `cargo check -p <crate>` per cut, one focused test at the
  branch end, and full `cargo test -p nile` only for CLI/integration changes.
  Concurrency is **machine-relative**: leave half the cores for the user and
  other builds, so `usable = nproc/2`, at most `usable/4` agents (cap 4),
  `CARGO_BUILD_JOBS=usable/agents` and the same `RUST_TEST_THREADS`, `nice -n 10`.
  On this 16-core host that is 2 agents × 4 jobs; on 8 cores 1 × 4. Check
  `uptime` before dispatch (wait when load ≥ `nproc`), allow ~4 GB RAM per agent,
  remember a debug target is 6–13 GB; `cargo test -p nile --test fixtures` on a
  warm shared media key is cheap enough for a focused run.
- `scripts/line-budget.sh` and `scripts/complexity-budget.sh` run in both gates:
  new Rust files <=800 code lines, functions <=120, files <=40 `pub` items,
  dead-code allowances zero; existing entries plus AGENTS.md only shrink (`--update`).
- `scripts/standards.sh` validates `docs/standards.toml` rule coverage;
  `scripts/standards-boundaries.sh` guards crate purity, expert/nile
  boundaries, the frozen dependency allowlist (record any addition in the
  script and commit) and ffmpeg/mpv argv. `scripts/version-check.sh`
  cross-checks `PROJECT_VERSION`/`HISTORY_VERSION` with comments and the
  fixed phrases in `PLAN.md`, `docs/pitfalls/sequences.md` and `docs/clipgen-port.md`.
- Run `scripts/check.sh --quick` while iterating: the full static/compiler/test
  half of CI (fmt, shellcheck, clippy/rustdoc, Python suites, `cargo test`,
  headless tests) without the release build, install and demo.
- Before pushing for review (and before a merge) run the full
  `CHECK_SKIP_INSTALL=1 scripts/check.sh` in the worktree; `--quick` is the
  iteration gate, not a substitute. For a batch of independent slices, run
  the quick gate per branch and **one** full integration gate on the merged
  tree before pushing `main`; rerun it only when `main` advanced with code or
  the merge resolved conflicts. It adds the release build and `demo.sh`
  but skips `scripts/install.sh` — that would `cargo install` the worktree
  binary into `~/.cargo/bin` and repoint the global `nile`/`nle`. `demo.sh`
  still uses the worktree's `target/release/nile`. A live `nile serve` or
  standalone `nile edit` in the worktree owns `demo-sandbox` and makes the
  gate's `refuse-live-session` step fail until it exits.
- The main checkout keeps running the full gate (with install) before a merge.
- A debug target is several GB (6–13 GB with integration tests); remove the
  tree after merge to reclaim it.

## CI waits

Block on the local gate, not on both CI runs. CI calls the same script: Linux
runs full `scripts/check.sh` (with `CHECK_SKIP_INSTALL=1`) then install/alias,
macOS runs `--quick` plus the release build, and Markdown-only pushes run
`--docs`. If the local full gate and review passed, merge without sitting on branch CI.

After a clean `--no-ff` merge where `main` had no code changes since the
branch base, the merged tree is the branch tree, so rerunning the full gate
on `main` is duplication. Rerun it when `main` advanced with code or the
merge resolved conflicts.

Push, then let CI run in the background and report the result; treat red as
a stop signal, not something to wait for in the loop. Wait before calling a
slice done for changes to `scripts/`, the workflows, build flags or
platform-sensitive code.

`shellcheck` is a local prerequisite: local runs warn when it is missing, CI
sets `CHECK_REQUIRE_SHELLCHECK=1` and fails instead. Install it (for example
`pacman -S shellcheck`) to keep the local gate equivalent to CI's Linux job.

## Cleanup

After merge: `git worktree remove .worktrees/<branch>`, delete the branch
locally and remotely, then `git worktree prune`. A dirty worktree needs a
deliberate `--force`; never discard someone else's tree by accident.
