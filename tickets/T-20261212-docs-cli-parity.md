kind: ticket
status: active
area: docs
branch: feat/docs-cli-parity
parent:
blocked-by:

# Guard the docs against CLI drift

## Context

`README.md` no longer carries the command reference; `docs/cli.md` does, and
the README keeps one paragraph naming where `:` verbs differ from `nile`
verbs. Both are hand-maintained, and nothing checks them against the parser.

The slice that pared the README (`docs/readme-pare`) shipped four real drifts
that a reviewer caught, not a test: `:detect` vs `nile detect-edits`, `:purge`
vs `nile purge-stumps`, missing `nile default`/`nile cache prune`/`nile edit`
flags in the "full" reference, and a "TUI-only" list that was wrong in both
directions.

The grammar battery already knows part of the truth:
`same_flags_parse_identically_in_cli_and_catalog`
(`crates/nle-cli/src/tests/grammar.rs:405`) names `speed` and `remove` as the
two parity exceptions, but it never reads a doc. `COMMAND_HELP`
(`crates/nle-cli/src/tui/keys/command/mod.rs:46`) is the TUI's own list.

## Acceptance

- [ ] `cargo test -p nile` gains a docs test that reads `docs/cli.md`, takes
      every `nile <verb>` token inside fenced blocks, and asserts the verb is a
      non-hidden subcommand of `Cli::command()`; a failure names file, line and
      token.
- [ ] The same test reads the README command-line paragraph in both directions:
      each `:verb` (`nile verb`) pair's command resolves, and each verb the
      paragraph calls TUI-only is in `COMMAND_HELP` (the line's own `:help`/`:?`
      handled explicitly).
- [ ] Feature-aware: under `--no-default-features` the `tui`-gated verbs
      (`edit`, and anything else gated) are skipped, not failed; the suite stays
      green in both feature sets.
- [ ] Reverse check: every non-hidden subcommand of `Cli::command()` appears in
      `docs/cli.md` (hidden internals and `help` excluded by name), so a new
      verb cannot ship undocumented.
- [ ] The guard is proven: one case feeds a mutated copy with a bogus verb and
      asserts the failure message, so an empty scan cannot pass silently.
- [ ] `scripts/check.sh` stays green; no new dependency (hand-rolled token
      scan, per the frozen runtime set).

## Plan

- Put it beside the existing battery in `crates/nle-cli/src/tests/grammar.rs`;
  it already builds `Cli` and documents the `speed`/`remove` exceptions.
- Read the docs with
  `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md"))` so
  the test is hermetic and needs no cwd.
- Scan fenced blocks line by line for the literal `nile ` prefix, take the next
  `[a-z][a-z0-9-]*` run, dedupe. Prose that says "nile" as the product name is
  outside the fences, so it cannot pollute the set; the README paragraph is
  scanned by its explicit `:verb` (`nile verb`) pair shape instead.
- Build the subcommand set once from `Cli::command().get_subcommands()`;
  `#[cfg(feature = "tui")]` supplies the skip list for `edit`. `nile project`
  and `nile edit` are real commands even though a stale binary may not know
  them — judge from the enum, never from `--help` output of an installed build.
- Keep `COMMAND_HELP` the TUI source of truth; if `help`/`?` should be checked
  too, add them to `COMMAND_HELP` rather than growing an allowlist.

## Outcome
