kind: ticket
status: active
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

- [ ] `scripts/parity.sh check` exits 0 on the branch head; its expected
      files live under `scripts/parity/` and are tracked.
- [ ] Renaming one clap flag (or one help line) makes the parity test fail
      with the exact differing path and line — prove it locally, then revert.
- [ ] The protocol snapshot covers every `Call` and `Reply` variant (the
      existing `all_calls` helper or an equivalent exhaustive walk), not a
      hand-picked subset.
- [ ] `scripts/measure-code.sh` prints per-crate code/test lines, `pub` item
      count, `allow(dead_code)` count, the worst functions and the
      `line-budget.sh` verdict; it writes nothing outside stdout.
- [ ] `scripts/check.sh --quick` is green; a Markdown-only change is not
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

Pending.
