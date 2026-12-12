kind: ticket
status: done
area: tooling
branch: refactor/code-parity-harness
parent: T-20261212-code-reduction-parity
blocked-by:

# Freeze the parity surface and measure the codebase

## Context

The code-reduction plan (`T-20261212-code-reduction-parity`) changes parser
plumbing, test scaffolding and the public API. The existing golden harness
(`crates/nle-cli/tests/fixtures.rs`) pins imports, the monitor EDL, frame
counts and PSNR, but nothing pins the *text* surface: recursive `nile --help`,
`:help`/`COMMAND_HELP`, or the protocol catalog. A refactor can therefore
silently drop a flag or reword an error and still pass.

There is also no single measurement output. The plan quotes 123,763 code
lines, 494 files and 2,019 tests; those numbers must be reproducible, and the
same script must show the delta after each slice.

## Acceptance

- [x] `scripts/parity.sh check` exits 0 on the branch head; its expected
      files live under `scripts/parity/` and are tracked.
- [x] Renaming one clap flag (or one help line) makes the parity test fail
      with the exact differing path and line — prove it locally, then revert.
- [x] The protocol snapshot covers every `Call` and `Reply` variant (the
      existing `all_calls` helper or an equivalent exhaustive walk), not a
      hand-picked subset.
- [x] `scripts/measure-code.sh` prints per-crate code/test lines, `pub` item
      count, `allow(dead_code)` count, the worst functions and the
      `line-budget.sh` verdict; it writes nothing outside stdout.
- [x] `scripts/check.sh --quick` is green; a Markdown-only change is not
      claimed as a gate pass for this ticket.

## Plan

1. **CLI help snapshot.** Add a test in `crates/nle-cli/src/tests/grammar/`
   that runs the built binary (`assert_cmd` is not a dependency; use
   `std::process::Command` with `env!("CARGO_BIN_EXE_nile")`) for
   `nile --help` and every subcommand found by walking `Cli::command()`
   recursively. Normalize the binary name/path and write one expected file
   per command path, or one concatenated file with path markers.
2. **`:cmd` snapshot.** Snapshot `COMMAND_HELP` and the `:help` output. The
   source is `nle-core`'s help constant, so this can be a `nle-core` unit
   test writing its own expected file, or a `nile-cli` test that prints it.
3. **Wire snapshot.** In `nle-protocol`, serialize one sample of every
   `Call` and `Reply` variant from the exhaustive test helper, sort by
   method, and compare against `tests/parity/wire.json` (pretty-printed).
   This is the same data the MCP/TUI send; a renamed field fails here.
4. **Script.** `scripts/parity.sh [check|capture]` runs those tests (or the
   narrow `cargo test -p ...` filters), normalizes paths, and diffs. Keep it
   dependency-free. `capture` is a deliberate, reviewed rewrite of the
   expected files.
5. **Measure.** `scripts/measure-code.sh` uses `git ls-files '*.rs'`, the
   same blank/comment filter as `scripts/line-budget.sh`, and awk/grep only.
   Print a stable table so two runs can be diffed.
6. Record the exact output and the gate `test totals` line in `## Outcome`.

Do not make this a second test framework: the tests stay ordinary `#[test]`s
and the script only orchestrates them.

## Outcome

Landed on `refactor/code-parity-harness` on top of `c9200efc` (code commit
`dc67c9e1`; this ticket close follows it).

**What exists now**

- `crates/nle-cli/src/tests/grammar/help.rs` renders the recursive clap tree
  with `Command::render_help` (the form the binary's `--help` prints) and
  snapshots it to `scripts/parity/cli-help.txt` (55 KB, 1,474 lines).
  `crates/nle-cli/tests/help.rs` runs the real binary for `nile --help` and
  compares the top-level section, proving the render and the process agree.
- The same module snapshots `COMMAND_HELP`, `EFFECT_USAGE` and `TRACK_USAGE`
  to `scripts/parity/cmd-help.txt`.
- `crates/nle-protocol/tests/parity.rs` serializes every sample from
  `all_calls()` through `Reply::encode` into `scripts/parity/wire.json`
  (42 methods). It asserts the sampled method set equals `Hello::methods`, so
  a newly added catalog method that `all_calls` forgot fails the test.
- `scripts/parity.sh [check|capture]` runs the three narrow tests;
  `UPDATE_PARITY=1` rewrites the tracked files for review.
- `scripts/measure-code.sh` prints a stable table: per-group files/raw/prod/
  test lines, `pub` items, `allow(dead_code)`, the `line-budget.sh` verdict and
  the largest production functions.

**Baseline at `c9200efc`**

| Measure | Value |
|---|---:|
| crates prod / test lines | 57,570 / 67,184 |
| crates total (prod+test) | 124,754 |
| all Rust prod / test lines | 92,553 / 79,929 |
| `nle-core` `pub` items | 696 |
| `allow(dead_code)` (all files) | 32 |
| `cfg_attr(not(feature = "tui"), allow(dead_code))` | 6 |
| `scripts/line-budget.sh` | ok |

The plan's 123,763 / 494 / 2,019 came from the older `99893a7d` tree; the
in-flight merges (`external-media-probes`, etc.) moved the counts, so the
script's output above is the new baseline. `crates total` is the number to
compare against the plan.

**Deviations**

- The measurement script uses python3 for the brace-aware function scan; it
  is a reporting tool, not part of `scripts/check.sh`, so the gate does not
  depend on it. Shellcheck still covers the wrapper.
- The CLI help snapshot is default-features (TUI) only: the headless binary
  has a smaller command tree and `flags.rs` already pins its action flags in
  both builds. The integration `--help` test is gated the same way.
- The wire snapshot normalizes wall-clock intent fields (`created`,
  `updated`, numeric `at`) to zero; the fake handler stamps them at capture
  time, and the snapshot pins the schema, not the clock.
- `render_long_help` did not match the binary's `--help`; the short
  `render_help` does. Recorded in `docs/rust-notes.md`.
- The wire file lives at `scripts/parity/wire.json` (the plan said
  `tests/parity/wire.json`) so all three snapshots sit together.

**Verified**

- `scripts/parity.sh check`: 2 + 1 + 1 tests, all pass; re-running it after a
  capture is byte-identical.
- Failure mode proven: changing `:split` in `COMMAND_HELP` failed the `:cmd`
  snapshot test; reverted before continuing.
- `scripts/check.sh --quick`: 3,428 passed, 0 failed, 0 ignored (includes the
  headless rerun).
- Full `CHECK_SKIP_INSTALL=1 scripts/check.sh`: completed through the
  release build and `demo.sh`'s final "Single demo" line (the same 3,428-test
  suite as `--quick`; the full run adds the release build and demo only).

**Not done**

- No help snapshot for the headless command tree (see deviations).
- No `scripts/check.sh` wiring for `scripts/parity.sh` itself; the snapshots
  are ordinary tests, so `cargo test` already enforces them.
- T2–T6 remain proposed.
