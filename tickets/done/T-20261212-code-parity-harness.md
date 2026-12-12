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

Landed on `refactor/code-parity-harness` on top of `c9200efc` (initial
`dc67c9e1`, review fixes in the commits that follow).

**What exists now**

- `crates/nle-cli/src/tests/grammar/help.rs` enumerates the visible command
  paths from `Cli::command()` and snapshots them to
  `scripts/parity/cli-paths.txt` / `cli-paths-headless.txt`.
- `crates/nle-cli/tests/help.rs` runs the real binary for every path
  (`nile <path> --help`) and snapshots the output to
  `scripts/parity/cli-help.txt` / `cli-help-headless.txt` (94 / 93 sections).
  This pins the long form, the `Usage: nile <path>` line and long-only text
  (e.g. the export encoder docs), not a guessed short render.
- The unit module snapshots `COMMAND_HELP`, `EFFECT_USAGE` and `TRACK_USAGE`
  to `scripts/parity/cmd-help.txt`.
- `crates/nle-protocol/tests/parity.rs` snapshots every `all_calls()` sample
  through `Reply::encode` into `scripts/parity/wire.json` (42 methods), with
  set-equality guards for both methods and reply kinds, plus
  `scripts/parity/actions.json` covering all 30 `sample_actions()` rows.
- `scripts/parity.sh [check|capture]` runs both feature sets. Capture needs
  `UPDATE_PARITY=1` **and** `PARITY_CAPTURE=1`; `scripts/check.sh` unsets both,
  so a stray marker cannot rewrite the goldens during the gate.
- `scripts/measure-code.sh` prints the stable table (and now actually scans
  production functions; `main` is the self-check).

**Baseline at `ceb345d0`**

| Measure | Value |
|---|---:|
| crates prod / test lines | 56,656 / 68,403 |
| crates total (prod+test) | 125,059 |
| all Rust prod / test lines | 80,698 / 92,089 |
| `nle-core` `pub` items | 696 |
| `allow(dead_code)` (all files) | 32 |
| `cfg_attr(not(feature = "tui"), allow(dead_code))` | 6 |
| `scripts/line-budget.sh` | ok |

The earlier 57,570 / 92,553 prod counts treated `tests.rs` / `*_tests.rs`
modules as production; the classification fix moves 11,855 lines to the test
column (the totals were already right). The plan's 123,763 / 494 / 2,019 came
from `99893a7d`; `crates total` above is the baseline to compare against.

**Review pass**

`nile-review` at `ceb345d0` found F01.1–F01.8; all are fixed:

- F01.1/F01.8: the snapshot is now the real binary output for every path, not
  `render_help` on a cloned subcommand; `docs/rust-notes.md` says so.
- F01.2: `is_test_path` was tested instead of called; the function table is
  populated and the script refuses a report that misses `main`.
- F01.3: `tests.rs` / `*_tests.rs` are classified as tests.
- F01.4: the reply-kind set is asserted alongside the method set.
- F01.5: headless snapshots exist and run in the `--no-default-features` gate.
- F01.6: capture requires both markers; `check.sh` unsets them.
- F01.7: `actions.json` pins every Action variant's field names and units.

**Deviations**

- The measurement script uses python3 for the brace-aware scan; it is a
  reporting tool, not part of `scripts/check.sh`.
- The wire snapshot normalizes wall-clock intent fields (`created`,
  `updated`, numeric `at`) to zero; the fake stamps them at capture time.
- The wire/action files live under `scripts/parity/` (the plan said
  `tests/parity/wire.json`) so all goldens sit together.

**Verified**

- `scripts/parity.sh check`: 2 + 1 + 1 + 1 + 2 tests, green; capture→check is
  byte-identical and leaves the tree clean.
- Failure modes proven: a changed `bench` help line fails with `line 46 in
  nile`; a lone `UPDATE_PARITY=1` does not rewrite `wire.json`.
- `scripts/check.sh --quick`: 3,431 passed, 0 failed, 0 ignored.
- Full `CHECK_SKIP_INSTALL=1 scripts/check.sh`: exit 0; `test totals: 3,431
  passed, 0 failed, 0 ignored`; headless 654 passed; `demo.sh` reached its
  final `Single demo` line.

Post-merge: `main` gained the `transcribe` reply and its `--audio-group` /
`--ranges` help after the review pin. The reply-kind guard caught the stale
expectation; `scripts/parity.sh capture` refreshed `wire.json` and both help
files in the follow-up commit.

**Not done**

- No golden for TUI notices/hints, `RpcError` codes or the wire `Event`
  catalog (parent contract items 3–4; later follow-ups).
- T2–T6 remain proposed.
